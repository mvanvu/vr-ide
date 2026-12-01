//! Verdicts and the gated merge (plan "Git writes", AC-O4, SEC-O1, SEC-O2).
//!
//! - report_verdict: a review (APPROVED / CHANGES_REQUESTED) or QC (QC_PASS / QC_FAIL) verdict
//!   is stored on the row as data, bound to the row's current task commit; a new commit clears
//!   it (orch/lifecycle.rs).
//! - merge_task: the row needs APPROVED, plus QC_PASS unless it is a light-tier row (Tags
//!   `light`, never with `security`), both on its current commit; its branch must pass
//!   [`TaskGit::branch_scope_ok`] with exactly that commit as its tip. Then, in the persistent
//!   integration worktree `.claude/worktrees/_integration`: `checkout_detach(master)`,
//!   `merge_no_ff(team/<id>)` (the merge's second parent must be the checked tip, so a commit
//!   made after the check never rides along), and the gates (the profile's guard plus the
//!   post-merge tests, run by the caller in a heavy slot). A conflict or a failing gate puts the
//!   row in `fix` with the output tail and leaves master alone. On a pass, master must not have
//!   moved since the build started, and `ff_only` moves it to the gated commit (the main
//!   worktree's HEAD must be `refs/heads/master`; git's refusal over local changes is surfaced,
//!   never forced). A master that moved meanwhile is a race: the build is redone from the new
//!   master, at most [`MAX_RETRIES`] times. After the fast-forward the task worktree's build
//!   output is deleted (`runtime::cleanup_worktree`), the worktree and its merged branch are
//!   removed through vr-git-write (USER-8), and the row becomes `done`: the only way the tools
//!   write `done`.
//! - Restart safety: the row is `merging` with `runtime.merge` (phase, base, tip, gated commit,
//!   prior status) written before each step, so a merge_task after a restart finishes a merge
//!   whose fast-forward already happened (cleanup + done, no gate rerun) or redoes the build
//!   (a merge left half-done in the integration worktree is aborted first).
//!
//! The integration worktree is shared: the caller runs one merge at a time per repo (the tools
//! keep a single merge job). Git and gates run outside the board's lock; every board write
//! reloads and finds the row again.

use std::fmt;
use std::path::{Path, PathBuf};

use vr_git_write::{Oid, WriteError};

use super::board::{MergeState, Row, Status, Verdict};
use super::lifecycle::{
    self, Boards, LifecycleError, Result, TaskGit, board_of, files_problem, position,
};
use super::runtime;

/// Rebuilds after the first integration build when master moved meanwhile.
pub const MAX_RETRIES: u32 = 2;
/// Characters of a verdict's text kept on the board.
pub const MAX_VERDICT_TEXT: usize = 8000;
/// Bytes of gate output kept on the row and returned.
pub const MAX_TAIL: usize = 16 * 1024;

pub const PHASE_BUILDING: &str = "building";
pub const PHASE_GATING: &str = "gating";
pub const PHASE_GATED: &str = "gated";
pub const PHASE_MERGED: &str = "merged";
pub const PHASE_FAILED: &str = "failed";

fn refuse<T>(text: impl Into<String>) -> Result<T> {
    Err(LifecycleError::Refused(text.into()))
}

/// The verdicts a reviewer or QC run reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerdictKind {
    Approved,
    ChangesRequested,
    QcPass,
    QcFail,
}

impl VerdictKind {
    pub const ALL: [VerdictKind; 4] = [
        VerdictKind::Approved,
        VerdictKind::ChangesRequested,
        VerdictKind::QcPass,
        VerdictKind::QcFail,
    ];

    pub fn parse(s: &str) -> Option<VerdictKind> {
        VerdictKind::ALL.into_iter().find(|v| v.as_str() == s)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            VerdictKind::Approved => "APPROVED",
            VerdictKind::ChangesRequested => "CHANGES_REQUESTED",
            VerdictKind::QcPass => "QC_PASS",
            VerdictKind::QcFail => "QC_FAIL",
        }
    }

    fn is_qc(self) -> bool {
        matches!(self, VerdictKind::QcPass | VerdictKind::QcFail)
    }
}

impl fmt::Display for VerdictKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether `word` is one of the row's Tags (split on commas and blanks, any case).
fn tagged(row: &Row, word: &str) -> bool {
    row.tags
        .split(|c: char| c == ',' || c.is_whitespace())
        .any(|t| t.trim_matches('`').eq_ignore_ascii_case(word))
}

/// A row needs its own QC_PASS before it merges, unless it is a light-tier row (Tags `light`);
/// a security row always needs it.
pub fn needs_qc(row: &Row) -> bool {
    !tagged(row, "light") || tagged(row, "security")
}

/// A stored verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reported {
    pub id: String,
    pub verdict: VerdictKind,
    pub commit: String,
    pub revision: u64,
}

/// Whether `given` (a full oid or a prefix of at least 12 hex digits) names `commit`.
fn names_commit(given: &str, commit: &str) -> bool {
    let given = given.trim().to_ascii_lowercase();
    (12..=64).contains(&given.len())
        && given.bytes().all(|b| b.is_ascii_hexdigit())
        && commit.to_ascii_lowercase().starts_with(&given)
}

/// Stores `verdict` (with its text, as data) on row `id` for the commit `judged` (full oid or
/// a prefix of at least 12 hex digits), which must be the row's current commit: a verdict on a
/// commit that has since been replaced is refused, never moved onto the new one.
pub fn report_verdict(
    boards: &impl Boards,
    id: &str,
    verdict: VerdictKind,
    judged: &str,
    text: &str,
) -> Result<Reported> {
    let text: String = text.chars().take(MAX_VERDICT_TEXT).collect();
    boards.with_board(|s| {
        s.reload()?;
        let board = board_of(s)?;
        let index = position(board, id)?;
        let row = &board.rows[index];
        if matches!(
            row.status_kind(),
            Some(Status::Done | Status::Dropped | Status::Split | Status::Merging)
        ) {
            return refuse(format!("{id} is {:?}; no verdict is taken now", row.status));
        }
        let Some(commit) = row.runtime.commit.clone() else {
            return refuse(format!(
                "{id} has no task commit yet; a verdict binds to the commit commit_task made"
            ));
        };
        if !names_commit(judged, &commit) {
            return refuse(format!(
                "the verdict names commit {judged:?}, but {id} is at {commit}; judge that commit \
                 (a full oid or at least 12 hex digits)"
            ));
        }
        let record = Verdict {
            verdict: verdict.as_str().to_owned(),
            commit: commit.clone(),
            text: text.clone(),
            at: lifecycle::now(),
        };
        let revision = s.update(|b| {
            let rt = &mut b.rows[index].runtime;
            rt.verdict = Some(verdict.as_str().to_owned());
            if verdict.is_qc() {
                rt.qc = Some(record);
            } else {
                rt.review = Some(record);
            }
        })?;
        Ok(Reported {
            id: id.to_owned(),
            verdict,
            commit,
            revision,
        })
    })
}

/// How the gates ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateOutcome {
    pub passed: bool,
    /// The output tail (at most [`MAX_TAIL`] bytes are kept).
    pub tail: String,
    pub log: Option<PathBuf>,
    /// The gate commands that were run (or meant to be), in order.
    pub ran: Vec<String>,
}

/// Runs the merge gates (guard + post-merge tests) in the integration worktree `cwd`.
pub trait Gates {
    fn run(&self, cwd: &Path) -> GateOutcome;
}

impl<F: Fn(&Path) -> GateOutcome> Gates for F {
    fn run(&self, cwd: &Path) -> GateOutcome {
        self(cwd)
    }
}

/// What merge_task did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeResult {
    /// Master was fast-forwarded to `commit` and the row is done.
    Merged {
        id: String,
        /// The gated merge commit master now points at (or already contained).
        commit: String,
        /// The task commit merged.
        tip: String,
        /// Integration builds run (1 + rebuilds after a race; 0 when a restart found the
        /// fast-forward already done).
        builds: u32,
        /// Finished a merge a restart left behind.
        recovered: bool,
        /// What the cleanup did (or why a step was skipped).
        cleanup: Vec<String>,
        /// The gate commands of the build that was fast-forwarded.
        gates: Vec<String>,
        revision: u64,
    },
    /// A conflict or a failing gate: master unchanged, the row in `fix`.
    Fix {
        id: String,
        reason: String,
        tail: String,
        log: Option<PathBuf>,
        gates: Vec<String>,
        /// What the leader does next.
        hint: String,
        revision: u64,
    },
}

/// A merge whose checks passed and whose row is now `merging`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub id: String,
    /// The task commit (== the branch tip [`TaskGit::branch_scope_ok`] returned).
    pub tip: String,
    /// The row's status before the merge (restored when the merge is refused).
    pub prior: String,
    /// A restart found master already at the gated commit: only cleanup and done are left.
    pub already: Option<String>,
    /// The row carried merge state from an earlier, unfinished merge_task.
    pub recovered: bool,
}

/// The last `max` bytes of `text`, from a character boundary.
pub(crate) fn tail_of(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_owned()
}

/// Changes row `id` (found again after a reload) and returns the new revision.
fn edit_row(boards: &impl Boards, id: &str, f: impl FnOnce(&mut Row)) -> Result<u64> {
    boards.with_board(|s| {
        s.reload()?;
        let index = position(board_of(s)?, id)?;
        Ok(s.update(|b| f(&mut b.rows[index]))?)
    })
}

fn read_row(boards: &impl Boards, id: &str) -> Result<Row> {
    boards.with_board(|s| {
        s.reload()?;
        let board = board_of(s)?;
        let index = position(board, id)?;
        Ok(board.rows[index].clone())
    })
}

/// The verdicts row needs on `commit`, or why it may not merge.
fn verdicts_ok(row: &Row, commit: &str) -> Result<()> {
    let id = &row.id;
    let on_commit = |v: &Option<Verdict>, want: VerdictKind| match v {
        Some(v) if v.verdict == want.as_str() && v.commit == commit => Ok(()),
        Some(v) if v.commit != commit => refuse(format!(
            "{id} needs {want} on its current commit {commit}; the last one ({}) was for {}",
            v.verdict, v.commit
        )),
        Some(v) => refuse(format!(
            "{id} needs {want} on {commit}; the last verdict is {}",
            v.verdict
        )),
        None => refuse(format!(
            "{id} needs {want} on its current commit {commit}; none was reported"
        )),
    };
    on_commit(&row.runtime.review, VerdictKind::Approved)?;
    if needs_qc(row) {
        on_commit(&row.runtime.qc, VerdictKind::QcPass)?;
    }
    Ok(())
}

/// A persisted merge that may be finished or redone (anything but a failed one).
fn unfinished(row: &Row) -> Option<&MergeState> {
    row.runtime
        .merge
        .as_ref()
        .filter(|m| m.phase != PHASE_FAILED)
}

/// Checks row `id` and marks it `merging` (persisted, so a restart finds it).
pub fn prepare(git: &TaskGit, boards: &impl Boards, id: &str) -> Result<Prepared> {
    let row = read_row(boards, id)?;
    let status = row.status_kind();
    if matches!(status, Some(Status::Done | Status::Dropped | Status::Split)) {
        return refuse(format!("{id} is {:?}; nothing to merge", row.status));
    }
    let left = unfinished(&row).cloned();
    let recovered = left.is_some() || status == Some(Status::Merging);
    let prior = match &left {
        Some(m) if !m.prior.is_empty() => m.prior.clone(),
        _ if status == Some(Status::Merging) => "review".to_owned(),
        _ => row.status.clone(),
    };
    // A restart after the fast-forward: master already holds the gated merge.
    if let Some(m) = &left {
        let master = git.writer().branch_oid(git.main())?;
        let gated = m.gated.as_deref();
        if m.phase == PHASE_MERGED || (m.phase == PHASE_GATED && gated == Some(master.as_str())) {
            let commit = gated.unwrap_or(master.as_str()).to_owned();
            edit_row(boards, id, |r| r.status = "merging".to_owned())?;
            return Ok(Prepared {
                id: id.to_owned(),
                tip: m.tip.clone(),
                prior,
                already: Some(commit),
                recovered: true,
            });
        }
    }
    if let Some(p) = files_problem(&row) {
        return refuse(p);
    }
    let branch = TaskGit::branch_of(id)?;
    if row.runtime.branch.as_deref() != Some(branch.as_str()) {
        return refuse(format!(
            "{id} records the branch {:?}, not {branch}",
            row.runtime.branch
        ));
    }
    let worktree = git.worktree_of(id).to_string_lossy().into_owned();
    if row.runtime.worktree.as_deref() != Some(worktree.as_str()) {
        return refuse(format!(
            "{id} records the worktree {:?}, not {worktree}",
            row.runtime.worktree
        ));
    }
    let Some(commit) = row.runtime.commit.clone() else {
        return refuse(format!("{id} has no task commit; call commit_task first"));
    };
    verdicts_ok(&row, &commit)?;
    // A main worktree off the main branch is refused before any build (ff_only checks again).
    let expected = format!("refs/heads/{}", git.main().as_str());
    let head = git.writer().main_head()?;
    if head.as_deref() != Some(expected.as_str()) {
        return Err(LifecycleError::Git(WriteError::WrongHead {
            expected: git.main().as_str().to_owned(),
            found: head.unwrap_or_else(|| "a detached HEAD".to_owned()),
        }));
    }
    // Review P2-8a F1/#11: the whole branch must be in scope, and the merge takes exactly the
    // tip that was checked, which must be the reviewed commit.
    let tip = git.branch_scope_ok(&row)?;
    if tip != commit {
        return refuse(format!(
            "{branch} is at {tip}, not at the reviewed commit {commit}; commit_task and a new \
             verdict first"
        ));
    }
    let state = MergeState {
        phase: PHASE_BUILDING.to_owned(),
        tip: tip.clone(),
        prior: prior.clone(),
        at: lifecycle::now(),
        ..MergeState::default()
    };
    boards.with_board(|s| {
        s.reload()?;
        let board = board_of(s)?;
        let index = position(board, id)?;
        let now = &board.rows[index];
        if now.runtime.commit.as_deref() != Some(commit.as_str())
            || verdicts_ok(now, &commit).is_err()
        {
            return refuse(format!(
                "{id} changed while its merge was checked; call again"
            ));
        }
        Ok(s.update(|b| {
            let r = &mut b.rows[index];
            r.status = "merging".to_owned();
            r.runtime.merge = Some(state);
        })?)
    })?;
    Ok(Prepared {
        id: id.to_owned(),
        tip,
        prior,
        already: None,
        recovered,
    })
}

/// Saves the merge step on the row.
fn persist(boards: &impl Boards, id: &str, f: impl FnOnce(&mut MergeState)) -> Result<u64> {
    edit_row(boards, id, |r| {
        let mut m = r.runtime.merge.clone().unwrap_or_default();
        f(&mut m);
        m.at = lifecycle::now();
        r.runtime.merge = Some(m);
    })
}

/// Puts the integration worktree on `oid`, clean. Anything left in it (a merge half-done by a
/// crash, files a gate wrote) makes the plain checkout unsafe, so the worktree is restored
/// instead (`integration_restore`, which touches only `_integration`); it must be clean
/// afterwards, so one bad run never carries into or blocks the next build.
fn detach(git: &TaskGit, oid: &Oid) -> Result<()> {
    let w = git.writer();
    let dirty = !w.integration_status()?.is_empty();
    if dirty || w.checkout_detach(oid).is_err() {
        w.integration_restore(oid)?;
    }
    let left = w.integration_status()?;
    if !left.is_empty() {
        return refuse(format!(
            "the integration worktree still has changes after a reset: {}",
            lifecycle::listed(&left)
        ));
    }
    Ok(())
}

/// `None` when the integration worktree is still on the gated merge `merged` with a clean
/// tree, else what changed (a gate that commits, checks out or writes files there).
fn integration_moved(git: &TaskGit, merged: &Oid) -> Result<Option<String>> {
    let w = git.writer();
    let mut what = Vec::new();
    match w.integration_head()? {
        Some(head) if head == *merged => {}
        Some(head) => what.push(format!(
            "the integration worktree HEAD moved from the gated merge {merged} to {head}"
        )),
        None => what.push(format!(
            "the integration worktree HEAD is no longer on the gated merge {merged}"
        )),
    }
    let changed = w.integration_status()?;
    if !changed.is_empty() {
        what.push(format!(
            "the gates changed the integration worktree (tracked or untracked files): {}",
            lifecycle::listed(&changed)
        ));
    }
    Ok((!what.is_empty()).then(|| what.join("\n")))
}

/// [`detach`] after a failed build; its failure is reported with the result, not dropped.
fn reset_note(git: &TaskGit, oid: &Oid) -> String {
    match detach(git, oid) {
        Ok(()) => String::new(),
        Err(e) => format!("\n(the integration worktree could not be reset to {oid}: {e})"),
    }
}

/// The main worktree must be on the main branch with no local change to a file the merge
/// brings, checked before the gates run (ff_only checks again right before it moves master).
fn main_ready(git: &TaskGit, base: &Oid, merged: &Oid) -> Result<()> {
    let w = git.writer();
    let expected = format!("refs/heads/{}", git.main().as_str());
    let head = w.main_head()?;
    if head.as_deref() != Some(expected.as_str()) {
        return Err(LifecycleError::Git(WriteError::WrongHead {
            expected: git.main().as_str().to_owned(),
            found: head.unwrap_or_else(|| "a detached HEAD".to_owned()),
        }));
    }
    let brought = w.diff_files(base, merged)?;
    let blocking: Vec<String> = w
        .main_changes()?
        .into_iter()
        .filter(|p| brought.iter().any(|b| b == p))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if !blocking.is_empty() {
        return Err(LifecycleError::Git(WriteError::Dirty(format!(
            "local changes to {} would be overwritten by the merge",
            lifecycle::listed(&blocking)
        ))));
    }
    Ok(())
}

/// What the leader does after a conflict: the task branch takes the main branch in first.
fn conflict_hint(git: &TaskGit, id: &str) -> String {
    format!(
        "master changed the same lines: set {id} back to in progress; in its worktree {} run \
         `git merge {}`, have the developer resolve the conflicted files, commit the merge \
         there; commit_task then records it (taken_over, new base); review/QC again and call \
         merge_task",
        git.worktree_of(id).display(),
        git.main().as_str()
    )
}

fn merge_message(row: &Row, branch: &str) -> String {
    let title: String = row
        .task
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(72)
        .collect();
    let title = title.trim();
    if title.is_empty() {
        format!("Merge {branch}")
    } else {
        format!("Merge {branch}: {title}")
    }
}

/// An error and whether the row should go back to its prior status (false once master moved).
struct Stop {
    err: LifecycleError,
    restore: bool,
}

impl From<LifecycleError> for Stop {
    fn from(err: LifecycleError) -> Self {
        Stop { err, restore: true }
    }
}

impl From<WriteError> for Stop {
    fn from(e: WriteError) -> Self {
        Stop::from(LifecycleError::Git(e))
    }
}

/// Runs a prepared merge to its end (see the module doc).
pub fn run(
    git: &TaskGit,
    boards: &impl Boards,
    plan: &Prepared,
    gates: &impl Gates,
) -> Result<MergeResult> {
    match run_steps(git, boards, plan, gates) {
        Ok(r) => Ok(r),
        Err(Stop {
            err,
            restore: false,
        }) => Err(err),
        Err(Stop { err, restore: true }) => {
            let prior = plan.prior.clone();
            let back = edit_row(boards, &plan.id, |r| {
                if r.status_kind() == Some(Status::Merging) {
                    r.status = prior;
                }
                r.runtime.merge = None;
            });
            match back {
                Ok(_) => Err(err),
                Err(e) => Err(LifecycleError::Refused(format!(
                    "{err}; the row stays merging (the board did not take its prior status back: \
                     {e}); call merge_task again"
                ))),
            }
        }
    }
}

/// Gives up a prepared merge that never ran: the row goes back to its prior status.
pub fn release(boards: &impl Boards, id: &str) -> Result<u64> {
    edit_row(boards, id, |r| {
        if r.status_kind() == Some(Status::Merging) {
            let prior = r.runtime.merge.as_ref().map(|m| m.prior.clone());
            r.status = prior
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "review".to_owned());
        }
        r.runtime.merge = None;
    })
}

/// [`prepare`] then [`run`].
pub fn merge_task(
    git: &TaskGit,
    boards: &impl Boards,
    id: &str,
    gates: &impl Gates,
) -> Result<MergeResult> {
    let plan = prepare(git, boards, id)?;
    run(git, boards, &plan, gates)
}

fn run_steps(
    git: &TaskGit,
    boards: &impl Boards,
    plan: &Prepared,
    gates: &impl Gates,
) -> std::result::Result<MergeResult, Stop> {
    let id = plan.id.as_str();
    if let Some(commit) = &plan.already {
        return finish(git, boards, plan, commit, 0, Vec::new());
    }
    let w = git.writer();
    let branch = TaskGit::branch_of(id)?;
    let tip = Oid::new(&plan.tip)?;
    let message = merge_message(&read_row(boards, id)?, branch.as_str());
    for attempt in 0..=MAX_RETRIES {
        let base = w.branch_oid(git.main())?;
        persist(boards, id, |m| {
            m.phase = PHASE_BUILDING.to_owned();
            m.base = base.as_str().to_owned();
            m.gated = None;
            m.attempt = attempt + 1;
        })?;
        detach(git, &base)?;
        let merged = match w.merge_no_ff(&branch, &message) {
            Ok(oid) => oid,
            Err(WriteError::Conflict(text)) => {
                let _ = w.merge_abort();
                let note = reset_note(git, &base);
                let hint = conflict_hint(git, id);
                return fix(
                    boards,
                    id,
                    "merge conflict",
                    &format!("{text}{note}"),
                    None,
                    Vec::new(),
                    hint,
                );
            }
            Err(e) => {
                let note = reset_note(git, &base);
                return Err(LifecycleError::Refused(format!("git: {e}{note}")).into());
            }
        };
        if merged == base {
            // "Already up to date": only fine when the reviewed commit really is in master
            // (the branch may have been moved back to an older commit meanwhile).
            if !w.is_ancestor(&tip, &base)? {
                return Err(LifecycleError::Refused(format!(
                    "{branch} no longer holds the reviewed commit {tip}; nothing was merged"
                ))
                .into());
            }
            return finish(git, boards, plan, base.as_str(), attempt + 1, Vec::new());
        }
        let parents = w.parents(&merged)?;
        if parents != [base.clone(), tip.clone()] {
            let note = reset_note(git, &base);
            return Err(LifecycleError::Refused(format!(
                "{branch} moved after its scope check (merged {}, checked {tip}); nothing was \
                 merged, call merge_task again{note}",
                parents
                    .get(1)
                    .map_or_else(|| "nothing".to_owned(), |p| p.as_str().to_owned())
            ))
            .into());
        }
        if let Err(e) = main_ready(git, &base, &merged) {
            let note = reset_note(git, &base);
            if note.is_empty() {
                return Err(e.into());
            }
            return Err(LifecycleError::Refused(format!("{e}{note}")).into());
        }
        persist(boards, id, |m| {
            m.phase = PHASE_GATING.to_owned();
            m.gated = Some(merged.as_str().to_owned());
        })?;
        let gate = gates.run(&w.integration_path());
        // A gate that changed the tree or moved HEAD did not test the commit that would be
        // fast-forwarded.
        let moved = integration_moved(git, &merged)?;
        if !gate.passed || moved.is_some() {
            let mut tail = gate.tail.clone();
            if let Some(what) = &moved {
                tail.push_str(&format!("\n{what}"));
            }
            // The merge is committed (detached) in the integration worktree; going back to
            // master drops it. Master never saw it.
            tail.push_str(&reset_note(git, &base));
            let hint = format!(
                "fix the failure in the task worktree, commit_task, review/QC again, then \
                 merge_task {id}"
            );
            return fix(
                boards,
                id,
                "merge gate failed",
                &tail,
                gate.log,
                gate.ran,
                hint,
            );
        }
        persist(boards, id, |m| m.phase = PHASE_GATED.to_owned())?;
        if w.branch_oid(git.main())? != base {
            continue;
        }
        // Last look right before master moves: the integration worktree must still hold the
        // gated merge, clean, or the gate result does not prove the commit being landed.
        if let Some(what) = integration_moved(git, &merged)? {
            let tail = format!("{what}{}", reset_note(git, &base));
            let hint = format!(
                "something moved the integration worktree after the gates passed; nothing was \
                 merged, master is unchanged; find what touched {} and call merge_task {id} again",
                w.integration_path().display()
            );
            return fix(
                boards,
                id,
                "integration worktree changed before the fast-forward",
                &tail,
                gate.log,
                gate.ran,
                hint,
            );
        }
        match w.ff_only(git.main(), &merged) {
            Ok(()) => {
                return finish(git, boards, plan, merged.as_str(), attempt + 1, gate.ran);
            }
            Err(WriteError::NotFastForward(_)) => continue,
            Err(e @ WriteError::HeadMoved { .. }) => {
                return Err(Stop {
                    err: LifecycleError::Refused(format!(
                        "{e}; {id} stays merging until that is sorted out"
                    )),
                    restore: false,
                });
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(LifecycleError::Refused(format!(
        "master moved during each of {} integration builds of {id}; nothing was merged, call \
         merge_task again",
        MAX_RETRIES + 1
    ))
    .into())
}

/// Conflict or failing gate: the row goes to `fix` with the output tail.
fn fix(
    boards: &impl Boards,
    id: &str,
    reason: &str,
    output: &str,
    log: Option<PathBuf>,
    gates: Vec<String>,
    hint: String,
) -> std::result::Result<MergeResult, Stop> {
    let tail = tail_of(output, MAX_TAIL);
    let kept = tail.clone();
    let revision = edit_row(boards, id, |r| {
        r.status = format!("fix ({reason})");
        let mut m = r.runtime.merge.clone().unwrap_or_default();
        m.phase = PHASE_FAILED.to_owned();
        m.tail = Some(kept);
        m.at = lifecycle::now();
        r.runtime.merge = Some(m);
    })
    .map_err(|e| {
        LifecycleError::Refused(format!(
            "{reason} for {id} (master unchanged) but the board did not take fix: {e}; output \
             tail: {}",
            tail_of(output, 2000)
        ))
    })?;
    Ok(MergeResult::Fix {
        id: id.to_owned(),
        reason: reason.to_owned(),
        tail,
        log,
        gates,
        hint,
        revision,
    })
}

/// After master holds the merge: record it, clean the task worktree up, mark the row done.
fn finish(
    git: &TaskGit,
    boards: &impl Boards,
    plan: &Prepared,
    commit: &str,
    builds: u32,
    gates: Vec<String>,
) -> std::result::Result<MergeResult, Stop> {
    let id = plan.id.as_str();
    let after = |e: LifecycleError| Stop {
        err: LifecycleError::Refused(format!(
            "master holds the merge {commit} of {id}, but the board did not record it: {e}; \
             call merge_task {id} again to finish"
        )),
        restore: false,
    };
    persist(boards, id, |m| {
        m.phase = PHASE_MERGED.to_owned();
        m.gated = Some(commit.to_owned());
        m.tail = None;
    })
    .map_err(after)?;

    let w = git.writer();
    let worktree = git.worktree_of(id);
    let mut cleanup = Vec::new();
    match runtime::cleanup_worktree(w.root(), &worktree) {
        Ok(c) => {
            cleanup.extend(
                c.removed
                    .iter()
                    .map(|p| format!("deleted build output {}", p.display())),
            );
            cleanup.extend(
                c.kept
                    .iter()
                    .map(|p| format!("kept {} (not ignored by git)", p.display())),
            );
        }
        Err(e) => cleanup.push(format!("build output not cleaned: {e}")),
    }
    let mut worktree_gone = false;
    match w.worktree_remove(&worktree) {
        Ok(()) => {
            worktree_gone = true;
            cleanup.push(format!("removed worktree {}", worktree.display()));
        }
        Err(e) => cleanup.push(format!("worktree kept: {e}")),
    }
    if worktree_gone {
        match TaskGit::branch_of(id).map(|b| (w.branch_delete(&b), b)) {
            Ok((Ok(()), b)) => cleanup.push(format!("deleted merged branch {b}")),
            Ok((Err(e), b)) => cleanup.push(format!("branch {b} kept: {e}")),
            Err(e) => cleanup.push(format!("branch kept: {e}")),
        }
    }
    let revision = edit_row(boards, id, |r| {
        r.status = "done".to_owned();
        if worktree_gone {
            r.runtime.worktree = None;
        }
    })
    .map_err(after)?;
    Ok(MergeResult::Merged {
        id: id.to_owned(),
        commit: commit.to_owned(),
        tip: plan.tip.clone(),
        builds,
        recovered: plan.recovered,
        cleanup,
        gates,
        revision,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orch::lifecycle::testkit::Repo;
    use crate::orch::lifecycle::{MAIN_BRANCH, Started};
    use crate::orch::store::{Access, BoardStore};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn open(r: &Repo) -> (TaskGit, Mutex<BoardStore>) {
        let git = TaskGit::open(&r.root, MAIN_BRANCH, r.opts()).unwrap();
        let store = BoardStore::open(&r.root, "x", Access::Owner(r.lock.clone())).unwrap();
        (git, Mutex::new(store))
    }

    fn row(boards: &Mutex<BoardStore>, id: &str) -> Row {
        let mut s = boards.lock().unwrap();
        s.reload().unwrap();
        s.board().unwrap().row(id).unwrap().clone()
    }

    fn revision(boards: &Mutex<BoardStore>) -> u64 {
        let mut s = boards.lock().unwrap();
        s.reload().unwrap();
        s.revision().unwrap()
    }

    fn refused<T: fmt::Debug>(r: Result<T>) -> String {
        match r {
            Err(LifecycleError::Refused(t)) => t,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    fn master(r: &Repo) -> String {
        r.git(&r.root, &["rev-parse", "master"])
    }

    /// T1 started, `src/a.rs` changed and committed by commit_task; returns the commit.
    fn committed(r: &Repo, git: &TaskGit, boards: &Mutex<BoardStore>) -> (Started, String) {
        let s = git.start_task(boards, "T1").unwrap();
        r.write(&s.worktree, "src/a.rs", "a2\n");
        let c = git.commit_task(boards, "T1", None).unwrap();
        (s, c.commit)
    }

    /// Reports `kind` for T1's current commit.
    fn verdict(boards: &Mutex<BoardStore>, kind: VerdictKind, text: &str) -> Result<Reported> {
        let commit = row(boards, "T1").runtime.commit.unwrap_or_default();
        report_verdict(boards, "T1", kind, &commit, text)
    }

    fn approve(boards: &Mutex<BoardStore>) {
        verdict(boards, VerdictKind::Approved, "ok").unwrap();
        verdict(boards, VerdictKind::QcPass, "walked").unwrap();
    }

    /// A gate that counts its runs, checks it sees the merged tree in the integration
    /// worktree, and passes.
    fn passing(r: &Repo, calls: &AtomicUsize) -> impl Fn(&Path) -> GateOutcome {
        let integration = r.root.join(".claude/worktrees/_integration");
        move |cwd: &Path| {
            calls.fetch_add(1, Ordering::SeqCst);
            assert_eq!(cwd, integration);
            assert_eq!(
                std::fs::read_to_string(cwd.join("src/a.rs")).unwrap(),
                "a2\n"
            );
            GateOutcome {
                passed: true,
                tail: "gate ok\n".into(),
                log: None,
                ran: vec!["fake gate".into()],
            }
        }
    }

    fn integration_head(r: &Repo) -> String {
        r.git(
            &r.root.join(".claude/worktrees/_integration"),
            &["rev-parse", "HEAD"],
        )
    }

    #[test]
    fn verdicts_are_stored_as_data_on_the_current_commit() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        git.start_task(&boards, "T1").unwrap();
        // No commit yet: nothing to bind a verdict to.
        let why = refused(report_verdict(
            &boards,
            "T1",
            VerdictKind::Approved,
            &"0".repeat(40),
            "x",
        ));
        assert!(why.contains("no task commit"), "{why}");
        let wt = git.worktree_of("T1");
        r.write(&wt, "src/a.rs", "a2\n");
        let c = git.commit_task(&boards, "T1", None).unwrap();
        let rev = revision(&boards);
        let hostile = "| pipes |\nnew line \u{1b}[31m ESC ".repeat(1000);
        let v = verdict(&boards, VerdictKind::ChangesRequested, &hostile).unwrap();
        assert_eq!(
            (v.commit.as_str(), v.revision),
            (c.commit.as_str(), rev + 1)
        );
        let rt = row(&boards, "T1").runtime;
        let review = rt.review.unwrap();
        assert_eq!(review.verdict, "CHANGES_REQUESTED");
        assert_eq!(review.text.chars().count(), MAX_VERDICT_TEXT);
        assert_eq!(rt.verdict.as_deref(), Some("CHANGES_REQUESTED"));
        // The markdown table keeps its rows: verdict text is never rendered into a cell.
        let md =
            std::fs::read_to_string(r.root.join(".ai-dev-team/workspace/02_tasks-x.md")).unwrap();
        assert!(!md.contains("pipes"), "{md}");
        verdict(&boards, VerdictKind::QcFail, "red").unwrap();
        let rt = row(&boards, "T1").runtime;
        assert_eq!(rt.qc.unwrap().verdict, "QC_FAIL");
        assert_eq!(rt.review.unwrap().verdict, "CHANGES_REQUESTED");
        // A new commit clears both verdicts.
        r.write(&wt, "src/a.rs", "a3\n");
        git.commit_task(&boards, "T1", None).unwrap();
        let rt = row(&boards, "T1").runtime;
        assert!(rt.review.is_none() && rt.qc.is_none() && rt.verdict.is_none());
        // Done rows take no verdict.
        assert!(
            refused(report_verdict(
                &boards,
                "T3",
                VerdictKind::Approved,
                &"0".repeat(40),
                ""
            ))
            .contains("done")
        );
        assert_eq!(VerdictKind::parse("QC_PASS"), Some(VerdictKind::QcPass));
        assert_eq!(VerdictKind::parse("approved"), None);
    }

    #[test]
    fn happy_path_fast_forwards_master_cleans_up_and_marks_done() {
        let r = Repo::new();
        // Build output the cleanup deletes: ignored through the repo's exclude file.
        r.write(&r.root, ".git/info/exclude", "target/\n");
        let (git, boards) = open(&r);
        let (s, commit) = committed(&r, &git, &boards);
        r.write(&s.worktree, "target/debug/big", "x");
        approve(&boards);
        let before = master(&r);
        let rev = revision(&boards);
        let calls = AtomicUsize::new(0);
        let out = merge_task(&git, &boards, "T1", &passing(&r, &calls)).unwrap();
        let MergeResult::Merged {
            commit: merged,
            tip,
            builds,
            recovered,
            cleanup,
            revision: done_rev,
            ..
        } = out
        else {
            panic!("{out:?}");
        };
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            (tip.as_str(), builds, recovered),
            (commit.as_str(), 1, false)
        );
        // Master is the gated merge: first parent the old master, second the task commit.
        assert_eq!(master(&r), merged);
        assert_eq!(
            r.git(&r.root, &["rev-list", "--parents", "-n", "1", &merged]),
            format!("{merged} {before} {commit}")
        );
        assert_eq!(
            std::fs::read_to_string(r.root.join("src/a.rs")).unwrap(),
            "a2\n"
        );
        assert_eq!(
            r.git(&r.root, &["symbolic-ref", "HEAD"]),
            "refs/heads/master"
        );
        // State counts: merging, building, gating, gated, merged, done.
        assert_eq!(done_rev, rev + 6);
        assert_eq!(revision(&boards), rev + 6);
        let t1 = row(&boards, "T1");
        assert_eq!(t1.status, "done");
        assert!(t1.runtime.worktree.is_none());
        let m = t1.runtime.merge.unwrap();
        assert_eq!(
            (m.phase.as_str(), m.gated.as_deref()),
            ("merged", Some(merged.as_str()))
        );
        // Cleanup: build output deleted, worktree removed, merged branch deleted.
        assert!(!s.worktree.exists(), "{cleanup:?}");
        assert!(
            cleanup.iter().any(|c| c.contains("deleted build output")),
            "{cleanup:?}"
        );
        assert!(
            cleanup
                .iter()
                .any(|c| c.contains("deleted merged branch team/T1"))
        );
        assert_eq!(r.git(&r.root, &["branch", "--list", "team/T1"]), "");
        // done only once: a second merge_task is refused.
        assert!(refused(merge_task(&git, &boards, "T1", &passing(&r, &calls))).contains("done"));
    }

    #[test]
    fn a_failing_gate_leaves_master_and_puts_the_row_in_fix() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let (s, _) = committed(&r, &git, &boards);
        approve(&boards);
        let before = master(&r);
        let rev = revision(&boards);
        let calls = AtomicUsize::new(0);
        let gate = |_: &Path| {
            calls.fetch_add(1, Ordering::SeqCst);
            GateOutcome {
                passed: false,
                tail: format!("{}error[E0308]: mismatched types\n", "x".repeat(40_000)),
                log: Some(PathBuf::from("/logs/run-1.log")),
                ran: vec!["fake gate".into()],
            }
        };
        let out = merge_task(&git, &boards, "T1", &gate).unwrap();
        let MergeResult::Fix {
            reason, tail, log, ..
        } = out
        else {
            panic!("{out:?}");
        };
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(reason, "merge gate failed");
        assert!(tail.len() <= MAX_TAIL && tail.ends_with("mismatched types\n"));
        assert_eq!(log, Some(PathBuf::from("/logs/run-1.log")));
        assert_eq!(master(&r), before);
        // The integration worktree is back on master; the task worktree stays for the fix.
        assert_eq!(integration_head(&r), before);
        assert!(s.worktree.exists());
        let t1 = row(&boards, "T1");
        assert_eq!(t1.status, "fix (merge gate failed)");
        let m = t1.runtime.merge.unwrap();
        assert_eq!(m.phase, "failed");
        assert!(m.tail.unwrap().contains("mismatched types"));
        // merging, building, gating, fix.
        assert_eq!(revision(&boards), rev + 4);
        // The fix commit clears the verdicts: no merge until they are reported again.
        r.write(&s.worktree, "src/a.rs", "a2 fixed\n");
        git.commit_task(&boards, "T1", None).unwrap();
        let why = refused(merge_task(&git, &boards, "T1", &gate));
        assert!(why.contains("APPROVED"), "{why}");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_merge_conflict_puts_the_row_in_fix_and_master_stays() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        committed(&r, &git, &boards);
        approve(&boards);
        r.write(&r.root, "src/a.rs", "a on master\n");
        r.git(&r.root, &["commit", "-q", "-am", "master edit"]);
        let before = master(&r);
        let calls = AtomicUsize::new(0);
        let out = merge_task(&git, &boards, "T1", &passing(&r, &calls)).unwrap();
        assert!(
            matches!(&out, MergeResult::Fix { reason, .. } if reason == "merge conflict"),
            "{out:?}"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(master(&r), before);
        assert_eq!(integration_head(&r), before);
        let integration = r.root.join(".claude/worktrees/_integration");
        assert_eq!(r.git(&integration, &["status", "--porcelain"]), "");
        assert!(row(&boards, "T1").status.starts_with("fix"));
    }

    #[test]
    fn a_dirty_main_worktree_or_another_head_refuses_and_master_stays() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        committed(&r, &git, &boards);
        approve(&boards);
        let prior = row(&boards, "T1").status;
        let before = master(&r);
        r.write(&r.root, "src/a.rs", "local edit\n");
        let calls = AtomicUsize::new(0);
        let err = merge_task(&git, &boards, "T1", &passing(&r, &calls)).unwrap_err();
        assert!(
            matches!(err, LifecycleError::Git(WriteError::Dirty(_))),
            "{err:?}"
        );
        assert_eq!(master(&r), before);
        assert_eq!(
            std::fs::read_to_string(r.root.join("src/a.rs")).unwrap(),
            "local edit\n"
        );
        let t1 = row(&boards, "T1");
        assert_eq!(t1.status, prior);
        assert!(t1.runtime.merge.is_none());

        // The main worktree on another branch: refused, master and that branch unchanged.
        r.git(&r.root, &["checkout", "-q", "--", "src/a.rs"]);
        r.git(&r.root, &["switch", "-q", "-c", "other"]);
        let err = merge_task(&git, &boards, "T1", &passing(&r, &calls)).unwrap_err();
        assert!(
            matches!(err, LifecycleError::Git(WriteError::WrongHead { .. })),
            "{err:?}"
        );
        assert_eq!(master(&r), before);
        assert_eq!(r.git(&r.root, &["rev-parse", "other"]), before);
        assert_eq!(row(&boards, "T1").status, prior);
        // A detached main HEAD is refused the same way.
        r.git(&r.root, &["switch", "-q", "--detach", "master"]);
        let err = merge_task(&git, &boards, "T1", &passing(&r, &calls)).unwrap_err();
        assert!(
            matches!(err, LifecycleError::Git(WriteError::WrongHead { .. })),
            "{err:?}"
        );
        assert_eq!(master(&r), before);
        // All three are found before any gate runs (ff_only would check again).
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        // A local change to a file the merge does not bring does not block it.
        r.git(&r.root, &["switch", "-q", "master"]);
        r.write(&r.root, "b.txt", "local b\n");
        let out = merge_task(&git, &boards, "T1", &passing(&r, &calls)).unwrap();
        assert!(matches!(out, MergeResult::Merged { .. }), "{out:?}");
        assert_eq!(
            std::fs::read_to_string(r.root.join("b.txt")).unwrap(),
            "local b\n"
        );
    }

    /// Commits `name` on master in the main worktree (another merge landing meanwhile).
    fn land_on_master(r: &Repo, name: &str) -> String {
        r.write(&r.root, name, "other work\n");
        r.git(&r.root, &["add", "--", name]);
        r.git(&r.root, &["commit", "-q", "-m", name]);
        master(r)
    }

    #[test]
    fn a_master_that_moves_during_the_gates_is_rebuilt_from() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let (_, commit) = committed(&r, &git, &boards);
        approve(&boards);
        let calls = AtomicUsize::new(0);
        let raced = Mutex::new(None);
        let gate = |cwd: &Path| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                *raced.lock().unwrap() = Some(land_on_master(&r, "c1.txt"));
            } else {
                // The rebuild has the other merge in its tree.
                assert!(cwd.join("c1.txt").exists());
            }
            GateOutcome {
                passed: true,
                tail: String::new(),
                log: None,
                ran: vec!["fake gate".into()],
            }
        };
        let out = merge_task(&git, &boards, "T1", &gate).unwrap();
        let MergeResult::Merged {
            commit: merged,
            builds,
            ..
        } = out
        else {
            panic!("{out:?}");
        };
        assert_eq!((calls.load(Ordering::SeqCst), builds), (2, 2));
        let raced = raced.lock().unwrap().clone().unwrap();
        assert_eq!(master(&r), merged);
        assert_eq!(
            r.git(&r.root, &["rev-list", "--parents", "-n", "1", &merged]),
            format!("{merged} {raced} {commit}")
        );
        assert_eq!(row(&boards, "T1").status, "done");
    }

    #[test]
    fn a_master_that_keeps_moving_gives_up_after_two_rebuilds() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        committed(&r, &git, &boards);
        approve(&boards);
        let prior = row(&boards, "T1").status;
        let calls = AtomicUsize::new(0);
        let gate = |_: &Path| {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            land_on_master(&r, &format!("c{n}.txt"));
            GateOutcome {
                passed: true,
                tail: String::new(),
                log: None,
                ran: vec!["fake gate".into()],
            }
        };
        let why = refused(merge_task(&git, &boards, "T1", &gate));
        assert!(why.contains("3 integration builds"), "{why}");
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        // Master holds only the other work, never the task.
        assert_eq!(
            std::fs::read_to_string(r.root.join("src/a.rs")).unwrap(),
            "a\n"
        );
        assert_eq!(r.git(&r.root, &["log", "-1", "--format=%s"]), "c2.txt");
        let t1 = row(&boards, "T1");
        assert_eq!(t1.status, prior);
        assert!(t1.runtime.merge.is_none());
    }

    #[test]
    fn out_of_scope_or_unreviewed_branch_work_is_refused_before_any_merge() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let (s, _) = committed(&r, &git, &boards);
        approve(&boards);
        let before = master(&r);
        let rev = revision(&boards);
        let calls = AtomicUsize::new(0);
        // A commit on the branch that commit_task did not make, touching an extra file.
        r.write(&s.worktree, "extra.txt", "x\n");
        r.git(&s.worktree, &["add", "extra.txt"]);
        r.git(&s.worktree, &["commit", "-q", "-m", "sneak"]);
        let why = refused(merge_task(&git, &boards, "T1", &passing(&r, &calls)));
        assert!(
            why.contains("outside the Files") && why.contains("extra.txt"),
            "{why}"
        );
        // An in-scope commit after the reviewed one: not the reviewed commit, refused too.
        r.git(&s.worktree, &["reset", "-q", "--hard", "HEAD~1"]);
        r.write(&s.worktree, "docs/n.md", "n\n");
        r.git(&s.worktree, &["add", "docs/n.md"]);
        r.git(&s.worktree, &["commit", "-q", "-m", "more"]);
        let why = refused(merge_task(&git, &boards, "T1", &passing(&r, &calls)));
        assert!(why.contains("not at the reviewed commit"), "{why}");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(master(&r), before);
        assert_eq!(revision(&boards), rev);
        assert!(!r.root.join(".claude/worktrees/_integration").exists());
    }

    #[test]
    fn a_missing_or_stale_verdict_refuses_and_light_rows_skip_qc() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let (_, commit) = committed(&r, &git, &boards);
        let calls = AtomicUsize::new(0);
        let gate = passing(&r, &calls);
        let rev = revision(&boards);
        let why = refused(merge_task(&git, &boards, "T1", &gate));
        assert!(
            why.contains("APPROVED") && why.contains("none was reported"),
            "{why}"
        );
        verdict(&boards, VerdictKind::ChangesRequested, "no").unwrap();
        let why = refused(merge_task(&git, &boards, "T1", &gate));
        assert!(why.contains("CHANGES_REQUESTED"), "{why}");
        verdict(&boards, VerdictKind::Approved, "ok").unwrap();
        let why = refused(merge_task(&git, &boards, "T1", &gate));
        assert!(why.contains("QC_PASS"), "{why}");
        verdict(&boards, VerdictKind::QcFail, "red").unwrap();
        assert!(refused(merge_task(&git, &boards, "T1", &gate)).contains("QC_FAIL"));
        // A verdict for an older commit does not count.
        boards
            .lock()
            .unwrap()
            .update(|b| {
                let rt = &mut b.rows[0].runtime;
                rt.qc = Some(Verdict {
                    verdict: "QC_PASS".into(),
                    commit: "0".repeat(40),
                    ..Verdict::default()
                });
            })
            .unwrap();
        let why = refused(merge_task(&git, &boards, "T1", &gate));
        assert!(why.contains("was for 0000"), "{why}");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        // 3 verdicts + 1 manual edit; refusals wrote nothing.
        assert_eq!(revision(&boards), rev + 4);
        // A light-tier row needs no QC; a light security row still does.
        boards
            .lock()
            .unwrap()
            .update(|b| b.rows[0].tags = "light, security".into())
            .unwrap();
        assert!(refused(merge_task(&git, &boards, "T1", &gate)).contains("QC_PASS"));
        boards
            .lock()
            .unwrap()
            .update(|b| b.rows[0].tags = "light".into())
            .unwrap();
        let out = merge_task(&git, &boards, "T1", &gate).unwrap();
        assert!(
            matches!(&out, MergeResult::Merged { tip, .. } if *tip == commit),
            "{out:?}"
        );
    }

    #[test]
    fn a_restart_mid_build_redoes_the_merge_from_a_half_merged_integration_worktree() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        committed(&r, &git, &boards);
        approve(&boards);
        // The first process marked the row merging, then died while the integration worktree
        // was in the middle of a conflicted merge.
        let plan = prepare(&git, &boards, "T1").unwrap();
        assert!(!plan.recovered);
        assert_eq!(row(&boards, "T1").status, "merging");
        let base = master(&r);
        let integration = r.root.join(".claude/worktrees/_integration");
        r.git(
            &r.root,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                integration.to_str().unwrap(),
                &base,
            ],
        );
        r.git(&r.root, &["branch", "scratch", &base]);
        r.write(&integration, "b.txt", "local\n");
        r.git(&integration, &["commit", "-q", "-am", "local"]);
        r.git(
            &r.root,
            &[
                "worktree",
                "add",
                "-q",
                r.dir.path().join("s").to_str().unwrap(),
                "scratch",
            ],
        );
        let scratch = r.dir.path().join("s");
        r.write(&scratch, "b.txt", "scratch\n");
        r.git(&scratch, &["commit", "-q", "-am", "scratch"]);
        let out = std::process::Command::new("git")
            .current_dir(&integration)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &r.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["merge", "-q", "scratch"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "the merge should conflict");
        assert!(!r.git(&integration, &["ls-files", "-u"]).is_empty());
        drop(plan);

        // A new process (new TaskGit) finishes it.
        let (git2, boards2) = open(&r);
        let calls = AtomicUsize::new(0);
        let out = merge_task(&git2, &boards2, "T1", &passing(&r, &calls)).unwrap();
        let MergeResult::Merged {
            commit, recovered, ..
        } = out
        else {
            panic!("{out:?}");
        };
        assert!(recovered);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(master(&r), commit);
        assert_eq!(row(&boards2, "T1").status, "done");
    }

    /// Board access that fails every call once `flag` exists, a given number of times.
    struct Flaky {
        inner: Mutex<BoardStore>,
        flag: PathBuf,
        failures: AtomicUsize,
    }

    impl Boards for Flaky {
        fn with_board<T>(&self, f: impl FnOnce(&mut BoardStore) -> Result<T>) -> Result<T> {
            if self.flag.exists()
                && self
                    .failures
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                    .is_ok()
            {
                return Err(LifecycleError::Board {
                    text: "injected board failure".into(),
                    revision: None,
                });
            }
            self.inner.with_board(f)
        }
    }

    #[test]
    fn a_restart_after_the_fast_forward_finishes_without_gating_again() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        committed(&r, &git, &boards);
        approve(&boards);
        // The main worktree's post-merge hook marks the moment master was fast-forwarded; from
        // then on the board refuses the next writes (the process "dies" before recording).
        let flag = r.dir.path().join("ff-done");
        let hook = r.root.join(".git/hooks/post-merge");
        r.write(
            &r.root,
            ".git/hooks/post-merge",
            &format!(
                "#!/bin/sh\n[ \"$(pwd -P)\" = \"{}\" ] && touch \"{}\"\nexit 0\n",
                r.root.display(),
                flag.display()
            ),
        );
        let mut perm = std::fs::metadata(&hook).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o755);
        std::fs::set_permissions(&hook, perm).unwrap();
        let flaky = Flaky {
            inner: boards,
            flag: flag.clone(),
            failures: AtomicUsize::new(3),
        };
        let calls = AtomicUsize::new(0);
        let why = refused(merge_task(&git, &flaky, "T1", &passing(&r, &calls)));
        assert!(why.contains("master holds the merge"), "{why}");
        assert!(flag.exists());
        let merged = master(&r);
        // The row is still merging (never put back to its prior status) and gated.
        let t1 = row(&flaky.inner, "T1");
        assert_eq!(t1.status, "merging");
        let m = t1.runtime.merge.unwrap();
        assert_eq!(
            (m.phase.as_str(), m.gated.as_deref()),
            ("gated", Some(merged.as_str()))
        );
        assert!(git.worktree_of("T1").exists());

        // Restart: a new process finishes cleanup and done; the gates do not run again.
        let (git2, boards2) = open(&r);
        let out = merge_task(&git2, &boards2, "T1", &passing(&r, &calls)).unwrap();
        let MergeResult::Merged {
            commit,
            builds,
            recovered,
            ..
        } = out
        else {
            panic!("{out:?}");
        };
        assert_eq!(
            (commit.as_str(), builds, recovered),
            (merged.as_str(), 0, true)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(master(&r), merged);
        assert_eq!(row(&boards2, "T1").status, "done");
        assert!(!git2.worktree_of("T1").exists());
    }

    #[test]
    fn a_verdict_names_the_commit_it_judged() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let (s, first) = committed(&r, &git, &boards);
        // The reviewer read `first`; a new commit lands before the leader reports.
        r.write(&s.worktree, "src/a.rs", "a3\n");
        let second = git.commit_task(&boards, "T1", None).unwrap().commit;
        let rev = revision(&boards);
        let why = refused(report_verdict(
            &boards,
            "T1",
            VerdictKind::Approved,
            &first,
            "",
        ));
        assert!(why.contains(&second), "{why}");
        // Too short a prefix, or not hex: refused too.
        assert!(
            refused(report_verdict(
                &boards,
                "T1",
                VerdictKind::Approved,
                &second[..8],
                ""
            ))
            .contains("12 hex")
        );
        assert!(
            refused(report_verdict(
                &boards,
                "T1",
                VerdictKind::Approved,
                "zzzzzzzzzzzzzzzz",
                ""
            ))
            .contains("12 hex")
        );
        assert_eq!(revision(&boards), rev);
        let v = report_verdict(
            &boards,
            "T1",
            VerdictKind::Approved,
            &second[..12].to_uppercase(),
            "",
        )
        .unwrap();
        assert_eq!(v.commit, second);
    }

    #[test]
    fn a_gate_that_dirties_the_integration_worktree_fails_and_never_wedges_the_next_merge() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let (s, _) = committed(&r, &git, &boards);
        approve(&boards);
        let before = master(&r);
        let calls = AtomicUsize::new(0);
        // The gate passes but rewrites a tracked file and leaves a generated one.
        let dirtying = |cwd: &Path| {
            calls.fetch_add(1, Ordering::SeqCst);
            std::fs::write(cwd.join("b.txt"), "regenerated\n").unwrap();
            std::fs::write(cwd.join("gen.out"), "g\n").unwrap();
            GateOutcome {
                passed: true,
                tail: "ok\n".into(),
                log: None,
                ran: vec!["guard".into()],
            }
        };
        let out = merge_task(&git, &boards, "T1", &dirtying).unwrap();
        let MergeResult::Fix { tail, gates, .. } = out else {
            panic!("{out:?}");
        };
        assert!(
            tail.contains("changed the integration worktree") && tail.contains("gen.out"),
            "{tail}"
        );
        assert_eq!(gates, ["guard"]);
        assert_eq!(master(&r), before);
        // The integration worktree was restored: clean, on master.
        let integration = r.root.join(".claude/worktrees/_integration");
        assert_eq!(r.git(&integration, &["status", "--porcelain"]), "");
        assert_eq!(integration_head(&r), before);
        // Leftovers from a crashed run are cleaned before the next build too.
        std::fs::write(integration.join("b.txt"), "crash leftover\n").unwrap();
        r.write(&s.worktree, "src/a.rs", "a2\n\n");
        git.commit_task(&boards, "T1", None).unwrap();
        approve(&boards);
        let clean_gate = |cwd: &Path| {
            assert_eq!(std::fs::read_to_string(cwd.join("b.txt")).unwrap(), "b\n");
            assert!(!cwd.join("gen.out").exists());
            GateOutcome {
                passed: true,
                tail: String::new(),
                log: None,
                ran: vec!["guard".into()],
            }
        };
        let out = merge_task(&git, &boards, "T1", &clean_gate).unwrap();
        assert!(matches!(out, MergeResult::Merged { .. }), "{out:?}");
    }

    #[test]
    fn a_gate_that_moves_the_integration_head_fails_and_master_stays() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let (s, _) = committed(&r, &git, &boards);
        approve(&boards);
        let before = master(&r);
        // The gate passes and leaves a clean tree, but on a commit of its own.
        let committing = |cwd: &Path| {
            r.git(
                cwd,
                &[
                    "-c",
                    "user.name=gate",
                    "-c",
                    "user.email=gate@example.invalid",
                    "commit",
                    "--allow-empty",
                    "-m",
                    "made by the gate",
                ],
            );
            assert_eq!(r.git(cwd, &["status", "--porcelain"]), "");
            GateOutcome {
                passed: true,
                tail: "ok\n".into(),
                log: None,
                ran: vec!["guard".into()],
            }
        };
        let out = merge_task(&git, &boards, "T1", &committing).unwrap();
        let MergeResult::Fix { reason, tail, .. } = out else {
            panic!("{out:?}");
        };
        assert_eq!(reason, "merge gate failed");
        assert!(tail.contains("HEAD moved from the gated merge"), "{tail}");
        assert_eq!(master(&r), before);
        assert_eq!(row(&boards, "T1").status, "fix (merge gate failed)");
        let integration = r.root.join(".claude/worktrees/_integration");
        assert_eq!(r.git(&integration, &["status", "--porcelain"]), "");
        assert_eq!(integration_head(&r), before);
        // The row merges once the gate behaves.
        r.write(&s.worktree, "src/a.rs", "a2\n\n");
        git.commit_task(&boards, "T1", None).unwrap();
        approve(&boards);
        let ok = |_: &Path| GateOutcome {
            passed: true,
            tail: String::new(),
            log: None,
            ran: vec!["guard".into()],
        };
        let out = merge_task(&git, &boards, "T1", &ok).unwrap();
        assert!(matches!(out, MergeResult::Merged { .. }), "{out:?}");
    }

    /// Board access that runs `touch` once, right after the row is saved as gated (the window
    /// between the gates and the fast-forward).
    struct TouchOnGated<F: Fn()> {
        inner: Mutex<BoardStore>,
        touch: F,
        done: AtomicUsize,
    }

    impl<F: Fn()> Boards for TouchOnGated<F> {
        fn with_board<T>(&self, f: impl FnOnce(&mut BoardStore) -> Result<T>) -> Result<T> {
            let out = self.inner.with_board(f)?;
            let gated = read_row(&self.inner, "T1")
                .ok()
                .and_then(|r| r.runtime.merge)
                .is_some_and(|m| m.phase == PHASE_GATED);
            if gated && self.done.fetch_add(1, Ordering::SeqCst) == 0 {
                (self.touch)();
            }
            Ok(out)
        }
    }

    #[test]
    fn an_integration_worktree_changed_after_the_gates_refuses_the_fast_forward() {
        fn integration_of(r: &Repo) -> PathBuf {
            r.root.join(".claude/worktrees/_integration")
        }
        // A file changes, or HEAD moves to another commit with a clean tree.
        fn file(r: &Repo) {
            std::fs::write(integration_of(r).join("b.txt"), "late write\n").unwrap();
        }
        fn head(r: &Repo) {
            r.git(&integration_of(r), &["checkout", "--detach", "HEAD^"]);
        }
        type Touch = fn(&Repo);
        let cases: [(Touch, &str); 2] =
            [(file, "b.txt"), (head, "HEAD moved from the gated merge")];
        for (touch, expected) in cases {
            let r = Repo::new();
            let (git, inner) = open(&r);
            committed(&r, &git, &inner);
            approve(&inner);
            let before = master(&r);
            let boards = TouchOnGated {
                inner,
                touch: || touch(&r),
                done: AtomicUsize::new(0),
            };
            let calls = AtomicUsize::new(0);
            let out = merge_task(&git, &boards, "T1", &passing(&r, &calls)).unwrap();
            let MergeResult::Fix {
                reason, tail, hint, ..
            } = out
            else {
                panic!("{out:?}");
            };
            assert!(boards.done.load(Ordering::SeqCst) > 0);
            assert_eq!(
                reason,
                "integration worktree changed before the fast-forward"
            );
            assert!(tail.contains(expected), "{tail}");
            assert!(hint.contains("master is unchanged"), "{hint}");
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            assert_eq!(master(&r), before);
            let t1 = row(&boards.inner, "T1");
            assert_eq!(
                t1.status,
                "fix (integration worktree changed before the fast-forward)"
            );
            assert_eq!(t1.runtime.merge.unwrap().phase, PHASE_FAILED);
            // Restored: clean, on master.
            assert_eq!(r.git(&integration_of(&r), &["status", "--porcelain"]), "");
            assert_eq!(integration_head(&r), before);
        }
    }

    #[test]
    fn a_commit_on_the_branch_after_the_scope_check_is_never_merged() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let (s, _) = committed(&r, &git, &boards);
        approve(&boards);
        let prior = row(&boards, "T1").status;
        let before = master(&r);
        let plan = prepare(&git, &boards, "T1").unwrap();
        // In scope, but not the checked tip.
        r.write(&s.worktree, "docs/late.md", "late\n");
        r.git(&s.worktree, &["add", "docs/late.md"]);
        r.git(&s.worktree, &["commit", "-q", "-m", "late"]);
        let calls = AtomicUsize::new(0);
        let why = refused(run(&git, &boards, &plan, &passing(&r, &calls)));
        assert!(why.contains("moved after its scope check"), "{why}");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(master(&r), before);
        assert_eq!(integration_head(&r), before);
        let t1 = row(&boards, "T1");
        assert_eq!(t1.status, prior);
        assert!(t1.runtime.merge.is_none());
    }

    #[test]
    fn up_to_date_finishes_only_when_the_reviewed_commit_is_in_master() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let (s, _) = committed(&r, &git, &boards);
        approve(&boards);
        let base = master(&r);
        let plan = prepare(&git, &boards, "T1").unwrap();
        // The branch is moved back to master's commit: git calls the merge up to date.
        r.git(&s.worktree, &["reset", "-q", "--hard", &base]);
        let calls = AtomicUsize::new(0);
        let why = refused(run(&git, &boards, &plan, &passing(&r, &calls)));
        assert!(why.contains("no longer holds the reviewed commit"), "{why}");
        assert_eq!(master(&r), base);
        assert!(s.worktree.exists());
        assert_ne!(row(&boards, "T1").status, "done");
        assert!(
            r.git(&r.root, &["branch", "--list", "team/T1"])
                .ends_with("team/T1")
        );
    }

    #[test]
    fn a_conflicted_row_gets_out_by_taking_master_into_its_branch() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let (s, _) = committed(&r, &git, &boards);
        approve(&boards);
        r.write(&r.root, "src/a.rs", "a on master\n");
        r.git(&r.root, &["commit", "-q", "-am", "master edit"]);
        let calls = AtomicUsize::new(0);
        let out = merge_task(&git, &boards, "T1", &passing(&r, &calls)).unwrap();
        let MergeResult::Fix { reason, hint, .. } = out else {
            panic!("{out:?}");
        };
        assert_eq!(reason, "merge conflict");
        assert!(
            hint.contains("git merge master") && hint.contains("taken_over"),
            "{hint}"
        );
        // The way out the hint names: master merged into the task branch, conflict resolved.
        let merge = std::process::Command::new("git")
            .current_dir(&s.worktree)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &r.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["merge", "-q", "master"])
            .output()
            .unwrap();
        assert!(!merge.status.success());
        r.write(&s.worktree, "src/a.rs", "a2\n");
        r.git(&s.worktree, &["add", "src/a.rs"]);
        r.git(&s.worktree, &["commit", "-q", "--no-edit"]);
        let master_now = master(&r);
        let c = git.commit_task(&boards, "T1", None).unwrap();
        assert!(c.taken_over);
        assert_eq!(c.files, ["src/a.rs"]);
        let rt = row(&boards, "T1").runtime;
        assert_eq!(rt.base.as_deref(), Some(master_now.as_str()));
        approve(&boards);
        let out = merge_task(&git, &boards, "T1", &passing(&r, &calls)).unwrap();
        assert!(matches!(out, MergeResult::Merged { .. }), "{out:?}");
        assert_eq!(
            std::fs::read_to_string(r.root.join("src/a.rs")).unwrap(),
            "a2\n"
        );
        // A merged side branch that is not part of master is not taken over.
        let r2 = Repo::new();
        let (git2, boards2) = open(&r2);
        let (s2, _) = committed(&r2, &git2, &boards2);
        r2.git(&r2.root, &["branch", "side", "master"]);
        let side = r2.dir.path().join("side");
        r2.git(
            &r2.root,
            &["worktree", "add", "-q", side.to_str().unwrap(), "side"],
        );
        r2.write(&side, "b.txt", "side\n");
        r2.git(&side, &["commit", "-q", "-am", "side"]);
        r2.git(&s2.worktree, &["merge", "-q", "--no-edit", "side"]);
        let why = refused(git2.commit_task(&boards2, "T1", None));
        assert!(why.contains("not made by commit_task"), "{why}");
    }
}
