//! The monitor's ai-dev-team work clone and the plugin's check (P4 M7a; D-WS2-8, D-WS2-9): what
//! `mon_pr` commits accepted text proposals with. Every step is chosen and checked by code
//! (USER-13); the model wrote only the edits.
//!
//! - Work clone: `team.plugin_work` (a user-level vr-ide setting, never local.md: a project file
//!   must not choose where vr-ide pushes) or `<state>/team/work`, cloned from `team.plugin_repo`
//!   when absent. Refused with one notice, the proposal left waiting, when its tree is dirty or it
//!   is not on `team.plugin_branch` ([`open_work`]). Its base reader ([`TreeReader`]) refuses a
//!   tree holding a symlink or a submodule.
//! - The check: `scripts/check-plugin.py` runs on a checkout of each commit when the commit has
//!   one ([`run_gate`], [`PluginCheck`]). Only a Text proposal with no code reason is committed
//!   ([`not_text`], SEC-M6).
//! - Nothing here pushes: `mon_pr` pushes only its `team-rules/<n>` pull request branch, never
//!   `team.plugin_branch`.
//! - [`reconcile`] (orchestrator start) settles the MR records an earlier vr-ide (whose approve
//!   pushed to `team.plugin_branch`) left in progress: `merged` when origin contains the commit,
//!   else its branch is removed and the proposal waits again; such a commit left on the work
//!   clone's branch is dropped by code, never handed to the user to push. A checkout an
//!   interrupted check left behind is removed.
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

use vr_git_write::{MainBranch, Oid, Options, PluginUrl, TreeEntry, WorkClone};

use crate::i18n::{self, Lang};
use crate::orch::merge::{GateOutcome, Gates, MAX_TAIL, tail_of};
use crate::orch::mon_model::{MrPhase, ProposalKind, ProposalState};
use crate::orch::mon_store::MonitorFile;
use crate::orch::mon_validate::{TreeReader, Validated};

/// The work clone under the state dir when `team.plugin_work` is empty.
pub const WORK_DIR: &str = "team/work";
/// The plugin's own check, run on each commit before its branch moves.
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
        let Some(python) = get("PATH").and_then(|p| find_program(&p, "python3")) else {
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

/// The first executable regular file `name` in an absolute folder of `path` (a `PATH` value):
/// relative entries are skipped, so the working folder never supplies the program.
pub(crate) fn find_program(path: &std::ffi::OsStr, name: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    path.as_bytes()
        .split(|&b| b == b':')
        .map(|d| PathBuf::from(std::ffi::OsStr::from_bytes(d)))
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|f| {
            f.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// Reads a pipe to its end on a thread (at most [`CHECK_OUTPUT_MAX`] bytes kept).
pub(crate) fn drain(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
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
pub(crate) fn collect(rx: mpsc::Receiver<Vec<u8>>) -> Vec<u8> {
    rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default()
}

// ---------------------------------------------------------------- the commit

/// Why `v` may not be committed in the plugin repository, if so: only a Text proposal with no
/// code reason is (SEC-M6: a proposal cannot change the check that gates it, D118-3), whatever
/// the caller let through.
pub(crate) fn not_text(v: &Validated) -> Option<String> {
    if v.proposal.kind == ProposalKind::Text && v.code_reasons.is_empty() {
        return None;
    }
    Some(format!(
        "the proposal changes code ({} reason(s)); only text proposals land in the plugin \
         repository",
        v.code_reasons.len()
    ))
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
/// progress): one left on the work clone's branch is dropped by [`reconcile`].
pub fn abandoned(file: &MonitorFile) -> Vec<Oid> {
    file.mrs
        .iter()
        .filter(|m| !m.phase.in_progress() && m.phase != MrPhase::Merged)
        .filter_map(|m| m.commit.as_deref().and_then(|c| Oid::new(c).ok()))
        .collect()
}

/// The plugin's check on a checkout of `commit`; passes without running anything when the
/// commit has no `scripts/check-plugin.py` (a regular file).
pub(crate) fn run_gate(
    work: &WorkClone,
    gate: &dyn Gates,
    scratch: &Path,
    commit: &Oid,
) -> Result<GateOutcome, vr_git_write::WriteError> {
    work.with_checkout(scratch, commit, |tree| {
        match std::fs::symlink_metadata(tree.join(CHECK_SCRIPT)) {
            Ok(m) if m.is_file() => gate.run(tree),
            _ => GateOutcome {
                passed: true,
                tail: format!("{CHECK_SCRIPT} is not in the commit; no check ran"),
                log: None,
                ran: Vec::new(),
            },
        }
    })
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

/// One notice about the work clone or a settled landing (D137: the text is in en.toml /
/// vi.toml, `[mon_apply]`).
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
