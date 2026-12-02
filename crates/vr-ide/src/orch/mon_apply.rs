//! Monitor D1 landing (P4 M7a; D118-3, D119-4/5/6; AC-M9, AC-M10): an approved text proposal
//! committed in the ai-dev-team work clone, checked with the plugin's own check, fast-forwarded
//! and pushed to `team.plugin_repo`. Every step is chosen and checked by code (USER-13); the
//! model wrote only the edits, which [`check_approval`] binds to the user's yes.
//!
//! - Work clone: `team.plugin_work` (a user-level vr-ide setting, never local.md: a project file
//!   must not choose where vr-ide pushes) or `<state>/team/work`, cloned from `team.plugin_repo`
//!   when absent. Refused with one notice, the proposal left waiting, when its tree is dirty, it
//!   is not on `team.plugin_branch`, or that branch holds commits origin does not have.
//! - Base: `origin/<branch>`, fetched from the configured URL right before validation
//!   ([`validate_d1`]) and again right before apply ([`apply_d1`]); [`TreeBase::load`] reads it
//!   both times through the clone's [`TreeReader`], which refuses a tree holding a symlink or a
//!   submodule.
//! - Apply: the validated post texts are committed on `team-rules/<n>` (plumbing, nothing is
//!   written through the work tree), `scripts/check-plugin.py` runs on a checkout of that commit
//!   when the commit has one, the local branch is fast-forwarded and pushed
//!   ([`WorkClone::plugin_push`]: the configured URL, refspec `<branch>:<branch>`, never forced,
//!   the user's credential helper). No URL, remote or branch comes from the proposal.
//! - Only a Text proposal with no code reason lands, checked after each [`check_approval`]
//!   (SEC-M6): a Code proposal is refused before anything is written, whatever the caller let
//!   through.
//! - After the push origin is fetched; if it contains the commit, the landing is merged. When
//!   that fetch fails, whether the push landed is unknown: nothing is undone, the record stays
//!   `pushing` and [`reconcile`] judges it. Otherwise the local branch goes back to
//!   `origin/<branch>`. When origin moved, the approval is checked again on the new tip (a
//!   changed target → `stale`), `team-rules/<n>` is rebuilt on it, the check reruns and the
//!   push is tried once more. A second failure, or a failure while origin did not move (a
//!   retry would fail the same way), is `push-failed` with one notice.
//! - A clone the user changed during the check is not fast-forwarded: nothing is pushed and
//!   the proposal waits ([`NoticeKind::WorkUnusable`]).
//! - [`reconcile`] (orchestrator start): an interrupted landing is `merged` when origin contains
//!   its commit; otherwise its branch is removed and the proposal waits again. A commit of a
//!   landing that did not land, left on the work clone's branch, is dropped by code (here and
//!   in [`apply_d1`] through [`Landing::left`]), never handed to the user to push. A checkout
//!   an interrupted check left behind is removed.
//!
//! Every call here runs git or the check: blocking, off the UI thread.

use std::ffi::OsString;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use vr_git_write::{
    MainBranch, Oid, Options, PluginUrl, RULES_BRANCH_PREFIX, TreeEntry, WorkClone,
};

use crate::i18n::{self, Lang};
use crate::orch::merge::{GateOutcome, Gates, MAX_TAIL, tail_of};
use crate::orch::mon_model::{
    Destination, MrPhase, MrRecord, Proposal, ProposalKind, ProposalState,
};
use crate::orch::mon_store::MonitorFile;
use crate::orch::mon_validate::{
    ApprovalError, ProposalContext, Reject, TreeBase, TreeReader, UserApproval, Validated,
    check_approval, validate_proposal,
};

/// The work clone under the state dir when `team.plugin_work` is empty.
pub const WORK_DIR: &str = "team/work";
/// The plugin's own check, run on the commit before it is pushed.
pub const CHECK_SCRIPT: &str = "scripts/check-plugin.py";
/// Wall limit of the check.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(600);
/// How often a running check looks at its cancel flag.
const CANCEL_POLL: Duration = Duration::from_millis(50);
/// Wall limit of one git call on the work clone (clone, fetch and push included).
const GIT_TIMEOUT: Duration = Duration::from_secs(300);
/// Output kept from the check before its tail is taken.
const CHECK_OUTPUT_MAX: usize = 1 << 20;

// ---------------------------------------------------------------- work clone

/// Where the work clone is and what it follows, from the user's vr-ide settings only.
#[derive(Debug, Clone)]
pub struct WorkConfig {
    pub dir: PathBuf,
    /// `team.plugin_repo`: the only URL fetched from and pushed to.
    pub repo: String,
    /// `team.plugin_branch`.
    pub branch: String,
    pub timeout: Duration,
    /// Environment git starts from (`None` = this process's), filtered by vr-git-write.
    pub git_env: Option<Vec<(OsString, OsString)>>,
}

impl WorkConfig {
    pub fn new(state_dir: &Path, team: &vr_config::TeamSettings) -> WorkConfig {
        WorkConfig {
            dir: work_dir(state_dir, team),
            repo: team.plugin_repo.clone(),
            branch: team.plugin_branch.clone(),
            timeout: GIT_TIMEOUT,
            git_env: None,
        }
    }
}

/// `team.plugin_work`, or `<state>/team/work` when it is empty (vr-config accepts only an
/// absolute path there).
pub fn work_dir(state_dir: &Path, team: &vr_config::TeamSettings) -> PathBuf {
    if team.plugin_work.is_empty() {
        state_dir.join(WORK_DIR)
    } else {
        PathBuf::from(&team.plugin_work)
    }
}

/// The work clone of `cfg`, cloned when the folder is absent, and ready for a landing (on the
/// branch, clean). A missing parent folder is never created: for `team.plugin_work` it is most
/// likely an unmounted disk or a typo, and a clone made there would land where the user does
/// not look; `<state>/team` is made by the team state code with its own checks.
pub fn open_work(cfg: &WorkConfig) -> Result<WorkClone, NoticeKind> {
    let dir = cfg.dir.display().to_string();
    let unusable = |e: &dyn std::fmt::Display| NoticeKind::WorkUnusable {
        dir: dir.clone(),
        error: e.to_string(),
    };
    let url = PluginUrl::new(&cfg.repo).map_err(|e| unusable(&e))?;
    let branch = MainBranch::new(&cfg.branch).map_err(|e| unusable(&e))?;
    let opts = Options {
        timeout: cfg.timeout,
        env: cfg.git_env.clone(),
        ..Options::default()
    };
    let work = match std::fs::symlink_metadata(&cfg.dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            WorkClone::clone_into(&cfg.dir, url, branch, opts)
        }
        _ => WorkClone::open(&cfg.dir, url, branch, opts),
    }
    .map_err(|e| unusable(&e))?;
    check_ready(&work)?;
    Ok(work)
}

/// On `team.plugin_branch` and clean, or the one notice that says why not.
fn check_ready(work: &WorkClone) -> Result<(), NoticeKind> {
    let dir = work.dir().display().to_string();
    let st = work.status().map_err(|e| NoticeKind::WorkUnusable {
        dir: dir.clone(),
        error: e.to_string(),
    })?;
    let branch = work.branch().as_str();
    if st.branch.as_deref() != Some(branch) {
        return Err(NoticeKind::WorkBranch {
            dir,
            found: st.branch.unwrap_or_else(|| "a detached HEAD".into()),
            branch: branch.to_owned(),
        });
    }
    if st.dirty {
        return Err(NoticeKind::WorkDirty { dir });
    }
    Ok(())
}

/// D1's base reader: the work clone's commits, a tree with a symlink or a submodule refused
/// (vr-git-write's tree rule, the same as the plugin clone's).
impl TreeReader for WorkClone {
    fn tree(&self, commit: &Oid) -> Result<Vec<TreeEntry>, String> {
        WorkClone::tree(self, commit).map_err(|e| e.to_string())
    }
    fn blobs(&self, oids: &[Oid], max_total: usize) -> Result<Vec<Vec<u8>>, String> {
        WorkClone::blobs(self, oids, max_total).map_err(|e| e.to_string())
    }
}

/// Fetches `origin/<branch>` and reads `targets` from it.
fn fetch_base(work: &WorkClone, targets: &[String]) -> Result<(Oid, TreeBase), NoticeKind> {
    let tip = work.fetch().map_err(|e| NoticeKind::FetchFailed {
        branch: work.branch().as_str().to_owned(),
        error: e.to_string(),
    })?;
    let base = TreeBase::load(work, &tip, targets).map_err(|e| NoticeKind::NotApplied {
        error: e.to_string(),
    })?;
    Ok((tip, base))
}

/// Validation of a proposal for D1: `origin/<branch>` fetched right now and read with
/// [`TreeBase::load`]; the destination is D1 whatever `ctx` says. `Err` is a notice (the
/// proposal is not judged), `Ok(Err)` the validation's refusal.
pub fn validate_d1(
    work: &WorkClone,
    proposal: &Proposal,
    ctx: &ProposalContext<'_>,
) -> Result<Result<Validated, Reject>, NoticeKind> {
    let (_, base) = fetch_base(work, &proposal.targets)?;
    let ctx = ProposalContext {
        destination: Destination::Repo,
        ..*ctx
    };
    Ok(validate_proposal(proposal, &base, &ctx))
}

// ---------------------------------------------------------------- the plugin's check

/// The default gate: `python3 scripts/check-plugin.py` in the checkout, a scrubbed
/// environment (`PATH`, `HOME`, `TMPDIR`, C locale, no bytecode files), its own process group
/// killed at the wall limit.
#[derive(Debug, Clone)]
pub struct PluginCheck {
    pub timeout: Duration,
    /// Environment the check takes `PATH`, `HOME` and `TMPDIR` from (`None` = this process's).
    pub env: Option<Vec<(OsString, OsString)>>,
    /// Set when vr-ide quits: the check's process group is killed at once and the check fails
    /// (nothing is pushed), instead of outliving vr-ide up to the wall limit.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Default for PluginCheck {
    fn default() -> Self {
        PluginCheck {
            timeout: CHECK_TIMEOUT,
            env: None,
            cancel: None,
        }
    }
}

impl Gates for PluginCheck {
    fn run(&self, cwd: &Path) -> GateOutcome {
        let ran = vec![format!("python3 {CHECK_SCRIPT}")];
        let failed = |tail: String| GateOutcome {
            passed: false,
            tail,
            log: None,
            ran: ran.clone(),
        };
        let base: Vec<(OsString, OsString)> = self
            .env
            .clone()
            .unwrap_or_else(|| std::env::vars_os().collect());
        let get = |k: &str| base.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        let Some(python) = get("PATH").and_then(|p| find_python(&p)) else {
            return failed("python3 was not found in PATH; the check could not run".into());
        };
        let mut cmd = Command::new(python);
        cmd.arg(CHECK_SCRIPT).current_dir(cwd).env_clear();
        for k in ["PATH", "HOME", "TMPDIR"] {
            if let Some(v) = get(k) {
                cmd.env(k, v);
            }
        }
        cmd.env("LC_ALL", "C.UTF-8")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => return failed(format!("the check could not start: {e}")),
        };
        let group = rustix::process::Pid::from_child(&child);
        let out = drain(child.stdout.take());
        let err = drain(child.stderr.take());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(child.wait());
        });
        let kill = || rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        let deadline = Instant::now() + self.timeout;
        let cancel = self.cancel.clone().unwrap_or_default();
        let status = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left.min(CANCEL_POLL)) {
                Ok(Ok(s)) => break s,
                Ok(Err(e)) => return failed(format!("the check could not be waited for: {e}")),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = kill();
                    return failed("the check could not be waited for".into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let stop = cancel.load(Ordering::SeqCst);
                    if !stop && Instant::now() < deadline {
                        continue;
                    }
                    let _ = kill();
                    let _ = rx.recv_timeout(Duration::from_secs(2));
                    return failed(if stop {
                        format!("{CHECK_SCRIPT} was stopped: vr-ide is quitting")
                    } else {
                        format!(
                            "{CHECK_SCRIPT} ran over {} s and was stopped",
                            self.timeout.as_secs()
                        )
                    });
                }
            }
        };
        let mut text = String::from_utf8_lossy(&collect(out)).into_owned();
        text.push_str(&String::from_utf8_lossy(&collect(err)));
        GateOutcome {
            passed: status.success(),
            tail: tail_of(&text, MAX_TAIL),
            log: None,
            ran,
        }
    }
}

fn find_python(path: &std::ffi::OsStr) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    path.as_bytes()
        .split(|&b| b == b':')
        .map(|d| PathBuf::from(std::ffi::OsStr::from_bytes(d)))
        .filter(|d| d.is_absolute())
        .map(|d| d.join("python3"))
        .find(|f| {
            f.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// Reads a pipe to its end on a thread (at most [`CHECK_OUTPUT_MAX`] bytes kept).
fn drain(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    if let Some(mut pipe) = pipe {
        std::thread::spawn(move || {
            let mut kept = Vec::new();
            let mut chunk = [0u8; 8192];
            while let Ok(n) = pipe.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let room = CHECK_OUTPUT_MAX.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..n.min(room)]);
            }
            let _ = tx.send(kept);
        });
    }
    rx
}

/// What a drained pipe gave, or nothing when a process the check left running holds it open.
fn collect(rx: mpsc::Receiver<Vec<u8>>) -> Vec<u8> {
    rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default()
}

// ---------------------------------------------------------------- apply

/// One D1 landing's inputs.
pub struct Landing<'a> {
    /// From [`open_work`].
    pub work: &'a WorkClone,
    /// The plugin's check ([`PluginCheck`] in production).
    pub gate: &'a dyn Gates,
    /// Absolute folder for the check's temporary checkout (`<state>/team`).
    pub scratch: &'a Path,
    pub ctx: ProposalContext<'a>,
    /// Commits of earlier landings that did not land ([`abandoned`] of the store): one left
    /// on the work clone's branch is dropped by code, never handed to the user to push.
    pub left: &'a [Oid],
}

/// How a landing ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// `origin/<branch>` contains the commit.
    Merged { commit: Oid },
    /// These targets changed on origin since the approval.
    Stale(Vec<String>),
    /// The plugin's check failed; nothing was pushed.
    GateFailed(String),
    /// The push failed twice (or in a way a retry cannot fix).
    PushFailed(String),
    /// The push ran but origin could not be read back, so whether it landed is unknown: the
    /// record stays `pushing` and [`reconcile`] judges it from origin.
    Unsettled(String),
    /// Nothing was written; the proposal stays waiting.
    Refused,
}

impl Outcome {
    /// The proposal's state after this outcome.
    pub fn state(&self) -> ProposalState {
        match self {
            Outcome::Merged { .. } => ProposalState::Merged,
            Outcome::Stale(_) => ProposalState::Stale,
            Outcome::GateFailed(_) => ProposalState::GateFailed,
            Outcome::PushFailed(_) => ProposalState::PushFailed,
            // Back to waiting at the next start, where reconcile settles it.
            Outcome::Unsettled(_) => ProposalState::Applying,
            Outcome::Refused => ProposalState::Waiting,
        }
    }
}

/// Why `v` may not land through D1, if so: only a Text proposal with no code reason does
/// (SEC-M6: a proposal cannot change the check that gates it, D118-3), whatever the caller
/// let through.
fn not_text(v: &Validated) -> Option<String> {
    if v.proposal.kind == ProposalKind::Text && v.code_reasons.is_empty() {
        return None;
    }
    Some(format!(
        "the proposal changes code ({} reason(s)); only text proposals land in the plugin \
         repository",
        v.code_reasons.len()
    ))
}

/// A landing's result: the outcome, its one notice and the MR record (none when nothing was
/// committed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub outcome: Outcome,
    pub notice: Notice,
    pub record: Option<MrRecord>,
}

/// Lands `stored` (approved by `approval`) as MR-`n`. `progress` sees the record at each phase
/// so the caller can persist it before the next step (an interrupted landing is settled by
/// [`reconcile`]).
pub fn apply_d1(
    l: &Landing<'_>,
    approval: &UserApproval,
    stored: &Proposal,
    n: u32,
    progress: &mut dyn FnMut(&MrRecord),
) -> Applied {
    let id = stored.id.clone();
    let refused = |kind: NoticeKind| Applied {
        outcome: Outcome::Refused,
        notice: Notice {
            proposal: id.clone(),
            kind,
        },
        record: None,
    };
    if approval.destination() != Destination::Repo {
        return refused(NoticeKind::NotApplied {
            error: "the approval is for a user-level override, not the work clone".into(),
        });
    }
    if let Err(kind) = check_ready(l.work) {
        return refused(kind);
    }
    let branch = format!("{RULES_BRANCH_PREFIX}{n}");
    match l.work.branch_oid(&branch) {
        Ok(None) => {}
        Ok(Some(_)) => return refused(NoticeKind::BranchExists { branch }),
        Err(e) => {
            return refused(NoticeKind::NotApplied {
                error: e.to_string(),
            });
        }
    }
    let (mut tip, base) = match fetch_base(l.work, &stored.targets) {
        Ok(b) => b,
        Err(kind) => return refused(kind),
    };
    let behind = match l.work.local_head() {
        Ok(local) => {
            matches!(l.work.contains(&tip, &local), Ok(true))
                || drop_left(l.work, &local, &tip, l.left)
        }
        Err(_) => false,
    };
    if !behind {
        return refused(NoticeKind::WorkAhead {
            dir: l.work.dir().display().to_string(),
            branch: l.work.branch().as_str().to_owned(),
        });
    }
    let mut v = match check_approval(approval, stored, &base, &l.ctx) {
        Ok(v) => v,
        Err(ApprovalError::Stale(targets)) => {
            return Applied {
                notice: Notice {
                    proposal: id.clone(),
                    kind: NoticeKind::Stale {
                        targets: targets.join(", "),
                    },
                },
                outcome: Outcome::Stale(targets),
                record: None,
            };
        }
        Err(e) => {
            return refused(NoticeKind::NotApplied {
                error: e.to_string(),
            });
        }
    };
    if let Some(error) = not_text(&v) {
        return refused(NoticeKind::NotApplied { error });
    }

    let mut rec = MrRecord {
        n,
        proposal: id.clone(),
        branch,
        phase: MrPhase::Branch,
        gate_log: String::new(),
        commit: None,
    };
    let mut commit = match build(l.work, &tip, &v, &rec.branch, None) {
        Ok(c) => c,
        Err(e) => {
            return refused(NoticeKind::NotApplied {
                error: e.to_string(),
            });
        }
    };
    rec.phase = MrPhase::Committed;
    rec.commit = Some(commit.to_string());
    progress(&rec);
    let mut tries = 0;
    loop {
        tries += 1;
        rec.phase = MrPhase::Gates;
        progress(&rec);
        let gate = match run_gate(l, &commit) {
            Ok(g) => g,
            Err(e) => {
                return end(
                    l.work,
                    rec,
                    &commit,
                    MrPhase::Failed,
                    Outcome::Refused,
                    NoticeKind::NotApplied {
                        error: e.to_string(),
                    },
                    progress,
                );
            }
        };
        if !gate.passed {
            rec.gate_log = gate.tail.clone();
            return end(
                l.work,
                rec,
                &commit,
                MrPhase::GateFailed,
                Outcome::GateFailed(gate.tail),
                NoticeKind::GateFailed,
                progress,
            );
        }
        // Without the script nothing checked the commit: the record and the notice say so.
        let checked = !gate.ran.is_empty();
        if !checked {
            rec.gate_log = gate.tail.clone();
        }
        if let Err(e) = l.work.fast_forward(&commit) {
            // The user changed the clone during the check (dirt, another branch): nothing
            // was pushed, so the proposal waits for a clean clone again.
            return end(
                l.work,
                rec,
                &commit,
                MrPhase::Failed,
                Outcome::Refused,
                NoticeKind::WorkUnusable {
                    dir: l.work.dir().display().to_string(),
                    error: e.to_string(),
                },
                progress,
            );
        }
        rec.phase = MrPhase::Pushing;
        progress(&rec);
        let pushed = l.work.plugin_push();
        let after = match l.work.fetch() {
            Ok(t) => t,
            Err(e) => {
                // Whether the push landed is unknown: nothing is undone or judged here, the
                // record stays `pushing` and reconcile asks origin.
                let error = match pushed {
                    Ok(()) => format!("pushed, but origin could not be read back: {e}"),
                    Err(p) => format!("{p}; origin could not be read back either: {e}"),
                };
                rec.gate_log = error.clone();
                progress(&rec);
                return Applied {
                    notice: Notice {
                        proposal: rec.proposal.clone(),
                        kind: NoticeKind::Unsettled {
                            mr: rec.n,
                            error: error.clone(),
                        },
                    },
                    outcome: Outcome::Unsettled(error),
                    record: Some(rec),
                };
            }
        };
        // A push reported as failed may still have landed (a dropped connection after the
        // server took it): origin decides.
        if matches!(l.work.contains(&after, &commit), Ok(true)) {
            let done = commit.clone();
            return end(
                l.work,
                rec,
                &commit,
                MrPhase::Merged,
                Outcome::Merged {
                    commit: done.clone(),
                },
                NoticeKind::Merged {
                    branch: l.work.branch().as_str().to_owned(),
                    commit: done.to_string(),
                    checked,
                },
                progress,
            );
        }
        let error = match pushed {
            Ok(()) => "origin does not hold the pushed commit".to_owned(),
            Err(e) => e.to_string(),
        };
        // The local branch never keeps a commit origin refused.
        let reset = l.work.reset_branch(&commit, &after);
        let moved = after != tip;
        if tries >= 2 || !moved || reset.is_err() {
            let (error, put_back) = match reset {
                Ok(()) => (error, true),
                Err(r) => (
                    format!("{error}; the work clone's branch was not put back: {r}"),
                    false,
                ),
            };
            return push_failed(l.work, rec, &commit, error, put_back, progress);
        }
        // Origin moved: rebuild on its tip, after the approval holds there too.
        tip = after;
        let base = match TreeBase::load(l.work, &tip, &stored.targets) {
            Ok(b) => b,
            Err(e) => return push_failed(l.work, rec, &commit, e.to_string(), true, progress),
        };
        v = match check_approval(approval, stored, &base, &l.ctx) {
            Ok(v) => v,
            Err(ApprovalError::Stale(targets)) => {
                let kind = NoticeKind::Stale {
                    targets: targets.join(", "),
                };
                return end(
                    l.work,
                    rec,
                    &commit,
                    MrPhase::Stale,
                    Outcome::Stale(targets),
                    kind,
                    progress,
                );
            }
            Err(e) => return push_failed(l.work, rec, &commit, e.to_string(), true, progress),
        };
        if let Some(error) = not_text(&v) {
            return end(
                l.work,
                rec,
                &commit,
                MrPhase::Failed,
                Outcome::Refused,
                NoticeKind::NotApplied { error },
                progress,
            );
        }
        match build(l.work, &tip, &v, &rec.branch, Some(&commit)) {
            Ok(c) => commit = c,
            Err(e) => return push_failed(l.work, rec, &commit, e.to_string(), true, progress),
        }
        rec.phase = MrPhase::Committed;
        rec.commit = Some(commit.to_string());
        progress(&rec);
    }
}

/// Ends a landing as `push-failed` with `error` (kept in the record and the one notice);
/// `put_back`: the work clone's branch is on origin again.
fn push_failed(
    work: &WorkClone,
    mut rec: MrRecord,
    commit: &Oid,
    error: String,
    put_back: bool,
    progress: &mut dyn FnMut(&MrRecord),
) -> Applied {
    rec.gate_log = error.clone();
    end(
        work,
        rec,
        commit,
        MrPhase::PushFailed,
        Outcome::PushFailed(error.clone()),
        NoticeKind::PushFailed { error, put_back },
        progress,
    )
}

/// Drops `local` from the work clone's branch (back to `tip`) when it is the commit of a
/// landing that did not land and its parent is on `tip`, so nothing but that commit leaves
/// the branch. Whether it did.
fn drop_left(work: &WorkClone, local: &Oid, tip: &Oid, left: &[Oid]) -> bool {
    if !left.contains(local) {
        return false;
    }
    let parent_on_tip = match work.parent(local) {
        Ok(Some(p)) => matches!(work.contains(tip, &p), Ok(true)),
        _ => false,
    };
    if !parent_on_tip {
        return false;
    }
    match work.reset_branch(local, tip) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("monitor: the work clone's branch stays on {local}: {e}");
            false
        }
    }
}

/// Commits of the store's MR records that ended without landing (not merged, not in
/// progress): [`Landing::left`].
pub fn abandoned(file: &MonitorFile) -> Vec<Oid> {
    file.mrs
        .iter()
        .filter(|m| !m.phase.in_progress() && m.phase != MrPhase::Merged)
        .filter_map(|m| m.commit.as_deref().and_then(|c| Oid::new(c).ok()))
        .collect()
}

/// Commits the validated post texts on `tip` and points `team-rules/<n>` at the commit
/// (created, or moved from `old`).
fn build(
    work: &WorkClone,
    tip: &Oid,
    v: &Validated,
    branch: &str,
    old: Option<&Oid>,
) -> Result<Oid, vr_git_write::WriteError> {
    let files: Vec<(String, Vec<u8>)> = v
        .files
        .iter()
        .map(|(t, f)| (t.clone(), f.post.clone().into_bytes()))
        .collect();
    let commit = work.commit_files(tip, &files, &v.proposal.commit_message)?;
    work.set_rules_branch(branch, &commit, old)?;
    Ok(commit)
}

/// The plugin's check on a checkout of `commit`; passes without running anything when the
/// commit has no `scripts/check-plugin.py` (a regular file).
fn run_gate(l: &Landing<'_>, commit: &Oid) -> Result<GateOutcome, vr_git_write::WriteError> {
    l.work.with_checkout(l.scratch, commit, |tree| {
        match std::fs::symlink_metadata(tree.join(CHECK_SCRIPT)) {
            Ok(m) if m.is_file() => l.gate.run(tree),
            _ => GateOutcome {
                passed: true,
                tail: format!("{CHECK_SCRIPT} is not in the commit; no check ran"),
                log: None,
                ran: Vec::new(),
            },
        }
    })
}

/// Ends a landing: `team-rules/<n>` is removed (the commit stays reachable from origin when
/// merged), the record gets its last phase and is reported.
#[allow(clippy::too_many_arguments)]
fn end(
    work: &WorkClone,
    mut rec: MrRecord,
    commit: &Oid,
    phase: MrPhase,
    outcome: Outcome,
    kind: NoticeKind,
    progress: &mut dyn FnMut(&MrRecord),
) -> Applied {
    if let Err(e) = work.delete_rules_branch(&rec.branch, commit) {
        tracing::warn!("monitor: {} was not removed: {e}", rec.branch);
    }
    rec.phase = phase;
    progress(&rec);
    Applied {
        notice: Notice {
            proposal: rec.proposal.clone(),
            kind,
        },
        outcome,
        record: Some(rec),
    }
}

/// Writes a landing's result into the store data: the proposal's state and the MR record
/// (replaced by number, else added).
pub fn record_applied(file: &mut MonitorFile, proposal: &str, applied: &Applied) {
    set_state(file, proposal, applied.outcome.state());
    if let Some(rec) = &applied.record {
        upsert(file, rec);
    }
}

/// Adds or replaces MR record `rec.n`.
pub fn upsert(file: &mut MonitorFile, rec: &MrRecord) {
    match file.mrs.iter_mut().find(|m| m.n == rec.n) {
        Some(m) => *m = rec.clone(),
        None => file.mrs.push(rec.clone()),
    }
}

fn set_state(file: &mut MonitorFile, proposal: &str, state: ProposalState) {
    if let Some(p) = file
        .proposals
        .iter_mut()
        .find(|p| p.proposal.id == proposal)
    {
        p.state = state;
    }
}

// ---------------------------------------------------------------- reconcile

/// Settles every MR record a crash or restart left in progress (run once by the orchestrating
/// vr-ide at start, before any apply or approve): `merged` when `origin/<branch>` contains its
/// commit; else `team-rules/<n>` is removed, the work clone's branch goes back to origin when
/// it holds the commit, the record is `aborted` and the proposal waits again. When origin
/// cannot be fetched nothing is settled (one notice per record; the next start tries again).
/// A commit of an earlier landing that did not land and still sits on the work clone's branch
/// (its undo failed) is dropped the same way, and a checkout an interrupted check left under
/// `scratch` (`<state>/team`) is removed.
pub fn reconcile(work: &WorkClone, scratch: &Path, file: &mut MonitorFile) -> Vec<Notice> {
    if let Err(e) = work.remove_stale_checkouts(scratch) {
        tracing::warn!("monitor: a checkout left by an interrupted check stays: {e}");
    }
    let open: Vec<usize> = (0..file.mrs.len())
        .filter(|&i| file.mrs[i].phase.in_progress())
        .collect();
    let stuck = work
        .local_head()
        .is_ok_and(|h| abandoned(file).contains(&h));
    if open.is_empty() && !stuck {
        return Vec::new();
    }
    let origin = match work.fetch() {
        Ok(t) => t,
        Err(e) => {
            return open
                .iter()
                .map(|&i| Notice {
                    proposal: file.mrs[i].proposal.clone(),
                    kind: NoticeKind::Unsettled {
                        mr: file.mrs[i].n,
                        error: e.to_string(),
                    },
                })
                .collect();
        }
    };
    let mut notices = Vec::new();
    for i in open {
        let rec = file.mrs[i].clone();
        let commit = rec.commit.as_deref().and_then(|c| Oid::new(c).ok());
        let merged = commit
            .as_ref()
            .is_some_and(|c| matches!(work.contains(&origin, c), Ok(true)));
        let named = work.branch_oid(&rec.branch).ok().flatten();
        if let Some(b) = &named
            && let Err(e) = work.delete_rules_branch(&rec.branch, b)
        {
            tracing::warn!("monitor: {} was not removed: {e}", rec.branch);
        }
        let (phase, state, kind) = if merged {
            let c = commit.map(|c| c.to_string()).unwrap_or_default();
            (
                MrPhase::Merged,
                ProposalState::Merged,
                NoticeKind::ReconcileMerged {
                    mr: rec.n,
                    commit: c,
                },
            )
        } else {
            (
                MrPhase::Aborted,
                ProposalState::Waiting,
                NoticeKind::ReconcileAborted { mr: rec.n },
            )
        };
        file.mrs[i].phase = phase;
        set_state(file, &rec.proposal, state);
        notices.push(Notice {
            proposal: rec.proposal,
            kind,
        });
    }
    // The records just aborted are among these: their commit leaves the branch here.
    if let Ok(local) = work.local_head() {
        drop_left(work, &local, &origin, &abandoned(file));
    }
    notices
}

// ---------------------------------------------------------------- notices

/// One notice about a proposal's D1 landing (D137: the text is in en.toml / vi.toml,
/// `[mon_apply]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub proposal: String,
    pub kind: NoticeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticeKind {
    WorkUnusable {
        dir: String,
        error: String,
    },
    WorkDirty {
        dir: String,
    },
    WorkBranch {
        dir: String,
        found: String,
        branch: String,
    },
    WorkAhead {
        dir: String,
        branch: String,
    },
    FetchFailed {
        branch: String,
        error: String,
    },
    BranchExists {
        branch: String,
    },
    NotApplied {
        error: String,
    },
    Stale {
        targets: String,
    },
    GateFailed,
    PushFailed {
        error: String,
        /// The work clone's branch is back on origin (else it still holds the commit).
        put_back: bool,
    },
    Merged {
        branch: String,
        commit: String,
        /// The plugin's check ran (else the commit had no check script).
        checked: bool,
    },
    ReconcileMerged {
        mr: u32,
        commit: String,
    },
    ReconcileAborted {
        mr: u32,
    },
    Unsettled {
        mr: u32,
        error: String,
    },
}

impl Notice {
    pub fn text(&self, lang: Lang) -> String {
        let id = &self.proposal;
        match &self.kind {
            NoticeKind::WorkUnusable { dir, error } => i18n::tf(
                lang,
                "mon_apply.work_unusable",
                &[("id", id), ("dir", dir), ("error", error)],
            ),
            NoticeKind::WorkDirty { dir } => {
                i18n::tf(lang, "mon_apply.work_dirty", &[("id", id), ("dir", dir)])
            }
            NoticeKind::WorkBranch { dir, found, branch } => i18n::tf(
                lang,
                "mon_apply.work_branch",
                &[
                    ("id", id),
                    ("dir", dir),
                    ("found", found),
                    ("branch", branch),
                ],
            ),
            NoticeKind::WorkAhead { dir, branch } => i18n::tf(
                lang,
                "mon_apply.work_ahead",
                &[("id", id), ("dir", dir), ("branch", branch)],
            ),
            NoticeKind::FetchFailed { branch, error } => i18n::tf(
                lang,
                "mon_apply.fetch_failed",
                &[("id", id), ("branch", branch), ("error", error)],
            ),
            NoticeKind::BranchExists { branch } => i18n::tf(
                lang,
                "mon_apply.branch_exists",
                &[("id", id), ("branch", branch)],
            ),
            NoticeKind::NotApplied { error } => i18n::tf(
                lang,
                "mon_apply.not_applied",
                &[("id", id), ("error", error)],
            ),
            NoticeKind::Stale { targets } => {
                i18n::tf(lang, "mon_apply.stale", &[("id", id), ("targets", targets)])
            }
            NoticeKind::GateFailed => i18n::tf(lang, "mon_apply.gate_failed", &[("id", id)]),
            NoticeKind::PushFailed {
                error,
                put_back: true,
            } => i18n::tf(
                lang,
                "mon_apply.push_failed",
                &[("id", id), ("error", error)],
            ),
            NoticeKind::PushFailed {
                error,
                put_back: false,
            } => i18n::tf(
                lang,
                "mon_apply.push_failed_kept",
                &[("id", id), ("error", error)],
            ),
            NoticeKind::Merged {
                branch,
                commit,
                checked: true,
            } => i18n::tf(
                lang,
                "mon_apply.merged",
                &[("id", id), ("branch", branch), ("commit", commit)],
            ),
            NoticeKind::Merged {
                branch,
                commit,
                checked: false,
            } => i18n::tf(
                lang,
                "mon_apply.merged_unchecked",
                &[
                    ("id", id),
                    ("branch", branch),
                    ("commit", commit),
                    ("script", &CHECK_SCRIPT),
                ],
            ),
            NoticeKind::ReconcileMerged { mr, commit } => i18n::tf(
                lang,
                "mon_apply.reconcile_merged",
                &[("id", id), ("mr", mr), ("commit", commit)],
            ),
            NoticeKind::ReconcileAborted { mr } => i18n::tf(
                lang,
                "mon_apply.reconcile_aborted",
                &[("id", id), ("mr", mr)],
            ),
            NoticeKind::Unsettled { mr, error } => i18n::tf(
                lang,
                "mon_apply.unsettled",
                &[("id", id), ("mr", mr), ("error", error)],
            ),
        }
    }
}

#[cfg(test)]
#[path = "mon_apply_tests.rs"]
mod tests;
