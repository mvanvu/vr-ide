//! Monitor proposals as one pull request per team run (D-WS2-8, D-WS2-9; AC-M1..AC-M5).
//!
//! Every accepted text proposal for the plugin repository is committed, as soon as vr-ide
//! accepts it, on the run's branch `team-rules/<n>` of the ai-dev-team work clone
//! (`team.plugin_work`): the first commit starts the branch on `origin/<team.plugin_branch>`
//! fetched now, pushes it and opens a pull request into `team.plugin_branch`; each later
//! proposal of the run is one more commit on the same branch, pushed (never forced). Nothing is
//! pushed to `team.plugin_branch`: review and merge happen on GitHub. Every step is chosen and
//! checked by code (USER-13):
//!
//! - Which run: [`run_key`] (the watched leader tab's team run id). Which proposal, when: the
//!   monitor thread takes the oldest waiting text proposal for the repository it has not taken
//!   before, one at a time, only while the monitor is on ([`next_auto`], [`claim_auto`]); the
//!   confirm dialog's Approve commits one through the same [`commit`] with the user's approval.
//! - Validation, the code/text class, the secret and name filters and the `safety` flag are
//!   `mon_validate`'s, run again on the branch's base; the plugin's `scripts/check-plugin.py`
//!   runs on each commit before the branch moves (`mon_apply::run_gate`). Commits are built with
//!   plumbing (`WorkClone::commit_files`): the work tree and the checked-out branch are never
//!   touched.
//! - Access (D-WS2-9): the branch is pushed with the user's git credential helper
//!   (`WorkClone::push_rules_branch`: the configured URL, a `team-rules/<n>` refspec only, no
//!   `+`, no `--force`); refused for access while gh is signed in, it is tried once more with
//!   `gh auth git-credential` as the only helper of that call. A refused push is tried once per
//!   run: later commits stay on the local branch and one notice gives the `git push` and `gh pr
//!   create` commands (a rejection by the branch's history says so instead). The pull request is
//!   opened with `gh` run as a plain program (no shell), only for a `https://github.com/<owner>/
//!   <repo>` plugin repository; any other URL or a local path gets the branch only.
//! - A pull request merged or closed on GitHub during the run ([`gh_state`]) closes the run's
//!   branch: the next proposal starts a new branch and pull request.
//! - `r` on a proposal `in PR` adds a revert commit to its branch; `d` reverts it the same way
//!   before it becomes an override ([`revert`]).
//! - The pull request's title and body are vr-ide's fixed template with the validated diff
//!   summary; text written by the model appears only inside indented blocks, as data
//!   ([`pr_body`]). Error text from git and gh is redacted before it reaches a notice.
//!
//! Every call here runs git, the check or gh: blocking, off the UI thread. [`WORK_LOCK`] keeps
//! the monitor thread's commits and the window's approve or revert from using the work clone at
//! the same time.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError, mpsc};
use std::time::Duration;

use vr_git_write::{Oid, RULES_BRANCH_PREFIX, WorkClone, WriteError};

use crate::ai::usage::shell_quote;
use crate::i18n::{self, Lang};
use crate::orch::merge::{Gates, tail_of};
use crate::orch::mon_apply::{self, CHECK_SCRIPT, WorkConfig};
use crate::orch::mon_digest::redact;
use crate::orch::mon_model::{
    Destination, PrCommit, PrRun, PrRunState, Proposal, ProposalKind, ProposalState, PushState,
};
use crate::orch::mon_store::{MonStoreError, MonitorFile, MonitorStore};
use crate::orch::mon_validate::{
    self, ApprovalError, BaseSource, ProposalContext, Reject, TreeBase, UserApproval, Validated,
};

/// Wall limit of one gh call.
pub const GH_TIMEOUT: Duration = Duration::from_secs(120);
/// Longest pull request body sent (GitHub takes 65 536 characters).
const BODY_MAX: usize = 60_000;
/// Characters of model text quoted per proposal in the pull request body.
const QUOTE_MAX: usize = 600;
/// Characters of an error tail kept in a notice.
const ERROR_MAX: usize = 400;

/// One work clone user at a time in this vr-ide (the orchestrator lock keeps other vr-ides out).
static WORK_LOCK: Mutex<()> = Mutex::new(());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------- configuration

/// `owner/name` of a GitHub repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhRepo {
    pub owner: String,
    pub name: String,
}

impl GhRepo {
    pub fn slug(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    /// `github.com/<owner>/<name>`: gh's `--repo` with its host, so no `GH_HOST` or gh
    /// default host sends the call elsewhere.
    pub fn repo_arg(&self) -> String {
        format!("{GITHUB_HOST}/{}", self.slug())
    }
}

/// The only host a pull request is opened on ([`github_repo`]).
const GITHUB_HOST: &str = "github.com";
/// gh variables that would pick another host, repository or token than the call names.
const GH_DROP_ENV: &[&str] = &[
    "GH_HOST",
    "GH_REPO",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
];

/// The GitHub repository of `url` when it is exactly `https://github.com/<owner>/<repo>`
/// (optional `.git` and trailing `/`); any other host, form or a local path is `None`: branch
/// only, no pull request (D-WS2-9).
pub fn github_repo(url: &str) -> Option<GhRepo> {
    let rest = url.strip_prefix("https://github.com/")?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let mut parts = rest.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let plain = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && !s.starts_with('-')
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    (plain(owner) && plain(name)).then(|| GhRepo {
        owner: owner.to_owned(),
        name: name.to_owned(),
    })
}

/// Where proposals are committed and how the pull request is opened, from the user's vr-ide
/// settings only (never a project file).
#[derive(Debug, Clone)]
pub struct PrConfig {
    pub work: WorkConfig,
    /// The GitHub repository of `team.plugin_repo`; `None`: branch only, no pull request.
    pub github: Option<GhRepo>,
    /// The gh program; `None`: looked up in the absolute folders of `PATH` when needed.
    pub gh: Option<PathBuf>,
    /// Environment gh starts from (`None` = this process's); `GIT_*` variables are dropped.
    pub env: Option<Vec<(OsString, OsString)>>,
    pub timeout: Duration,
}

impl PrConfig {
    pub fn new(work: WorkConfig) -> PrConfig {
        PrConfig {
            github: github_repo(&work.repo),
            gh: None,
            env: None,
            timeout: GH_TIMEOUT,
            work,
        }
    }
}

/// The team run proposals are committed for (code-chosen, USER-13): the watched leader tab's
/// team run id (`ai::run_record::RunId`), else [`NO_RUN`]. The run id, not the leader's claude
/// session, names the run: `/clear`, an account switch, a restart or a reopened tab gives the
/// leader a new session but keeps its run.
pub fn run_key(team_run: Option<&str>) -> String {
    match team_run {
        Some(r) if !r.is_empty() => format!("team:{r}"),
        _ => NO_RUN.to_owned(),
    }
}

/// The key while no leader tab's team run is known (the tab closed, or restarting): nothing is
/// committed under it ([`validate_for_pr`] and [`commit`] refuse it before any git call), so a
/// commit never opens a branch beside its run's or lands on another run's; the proposal waits
/// until the run is known again.
pub const NO_RUN: &str = "";

/// The notice of a commit of `id` refused under [`NO_RUN`].
fn no_run(lang: Lang, id: &str) -> String {
    i18n::tf(lang, "mon_pr.no_run", &[("id", &id)])
}

/// The key a run was stored under when runs were named by the leader's claude session.
fn legacy_key(session: &str) -> String {
    format!("leader:{session}")
}

/// Gives `run` the open run a store written before runs were named by the team run id keeps
/// under the watched leader's session (`leader:<session>`), when `run` has no open run of its
/// own: the branch and pull request of a run in flight across the upgrade take its later
/// commits. Only the current session's newest open run is taken; true when one was. While a
/// commit or revert holds the work clone it waits for a later call (false).
pub fn adopt_legacy(
    store: &Mutex<MonitorStore>,
    session: &str,
    run: &str,
) -> Result<bool, MonStoreError> {
    if session.is_empty() || run.is_empty() {
        return Ok(false);
    }
    let legacy = legacy_key(session);
    let wanted = |f: &MonitorFile| f.pr.open_run(run).is_none() && f.pr.open_run(&legacy).is_some();
    if !wanted(lock(store).data()) {
        return Ok(false);
    }
    // An approve or revert reads the run's branch under the clone's lock: the key never moves
    // between its look-up and its record.
    let _held = match WORK_LOCK.try_lock() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => return Ok(false),
    };
    let mut took = false;
    update(store, |f| {
        took = false;
        if f.pr.open_run(run).is_some() {
            return;
        }
        if let Some(r) =
            f.pr.runs
                .iter_mut()
                .rev()
                .find(|r| r.run == legacy && r.state == PrRunState::Open)
        {
            r.run = run.to_owned();
            took = true;
        }
    })?;
    Ok(took)
}

// ---------------------------------------------------------------- notes

/// One notice of a commit or revert job (the text is in en.toml / vi.toml, `[mon_pr]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrNote {
    pub warn: bool,
    pub text: String,
}

fn info(text: String) -> PrNote {
    PrNote { warn: false, text }
}

fn warn(text: String) -> PrNote {
    PrNote { warn: true, text }
}

/// A commit id as notices and the Monitor view show it.
pub(crate) fn short(oid: &str) -> String {
    oid.chars().take(12).collect()
}

/// Error text of git or gh as a notice shows it: secrets redacted, one bounded tail.
fn clean(error: &str) -> String {
    let flat = error.replace(['\n', '\r'], " ");
    tail_of(redact(flat.trim()).as_str(), ERROR_MAX)
}

// ---------------------------------------------------------------- the store

/// One store write through the Owner handle, tried again once when another writer moved the
/// file on (the handle then holds the newer state and `edit` runs on it).
fn update(
    store: &Mutex<MonitorStore>,
    mut edit: impl FnMut(&mut MonitorFile),
) -> Result<(), MonStoreError> {
    let mut g = lock(store);
    match g.update(&mut edit) {
        Err(MonStoreError::Stale { .. }) => g.update(&mut edit).map(drop),
        r => r.map(drop),
    }
}

fn set_state(f: &mut MonitorFile, id: &str, from: ProposalState, to: ProposalState) {
    if let Some(r) = f
        .proposals
        .iter_mut()
        .find(|p| p.proposal.id == id && p.state == from)
    {
        r.state = to;
    }
}

fn mark_tried(f: &mut MonitorFile, id: &str) {
    if !f.pr.tried.iter().any(|t| t == id) {
        f.pr.tried.push(id.to_owned());
    }
}

fn is_repo_text(p: &Proposal) -> bool {
    p.kind == ProposalKind::Text && p.destination == Destination::Repo
}

/// The proposal the automatic commit takes next (D-WS2-8, AC-M3): only while the monitor is
/// on, none while a text proposal for the repository is `applying` (one commit at a time), the
/// oldest waiting text proposal for the repository it has not taken before.
pub fn next_auto(file: &MonitorFile) -> Option<String> {
    if !file.state.on {
        return None;
    }
    let busy = file
        .proposals
        .iter()
        .any(|p| p.state == ProposalState::Applying && is_repo_text(&p.proposal));
    if busy {
        return None;
    }
    file.proposals
        .iter()
        .find(|p| {
            p.state == ProposalState::Waiting
                && is_repo_text(&p.proposal)
                && !file.pr.tried.contains(&p.proposal.id)
        })
        .map(|p| p.proposal.id.clone())
}

/// Takes `id` for the automatic commit in one store write: when it is still what [`next_auto`]
/// picks, it becomes `applying` and is marked as taken (never taken twice). False when another
/// writer got there first.
pub fn claim_auto(store: &Mutex<MonitorStore>, id: &str) -> Result<bool, MonStoreError> {
    let mut got = false;
    update(store, |f| {
        got = false;
        if next_auto(f).as_deref() != Some(id) {
            return;
        }
        set_state(f, id, ProposalState::Waiting, ProposalState::Applying);
        mark_tried(f, id);
        got = true;
    })?;
    Ok(got)
}

/// The rules findings of `scan` (a proposal cites them).
pub fn rules_of(f: &MonitorFile, scan: &str) -> Vec<String> {
    f.findings
        .iter()
        .filter(|x| {
            x.scan_id == scan && x.finding.class == crate::orch::mon_model::FindingClass::Rules
        })
        .map(|x| x.finding.id.clone())
        .collect()
}

// ---------------------------------------------------------------- gh

/// The environment gh starts from: `cfg`'s, else this process's.
fn gh_base_env(cfg: &PrConfig) -> Vec<(OsString, OsString)> {
    cfg.env
        .clone()
        .unwrap_or_else(|| std::env::vars_os().collect())
}

/// The gh program: `cfg.gh`, else gh in the absolute folders of `PATH`.
fn gh_program(cfg: &PrConfig, base: &[(OsString, OsString)]) -> Result<PathBuf, String> {
    match &cfg.gh {
        Some(p) => Ok(p.clone()),
        None => {
            let path = base
                .iter()
                .find(|(k, _)| k == "PATH")
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            mon_apply::find_program(&path, "gh")
                .ok_or_else(|| "gh was not found in PATH".to_owned())
        }
    }
}

/// Runs gh with `args` (no shell), `stdin` as its input, in `/`, with the environment of `cfg`
/// minus `GIT_*` and [`GH_DROP_ENV`], prompts and colour off, its own process group killed at
/// the wall limit. The output on success, else the redacted error tail.
fn gh(cfg: &PrConfig, args: &[&str], stdin: Option<&[u8]>) -> Result<String, String> {
    let base = gh_base_env(cfg);
    let program = gh_program(cfg, &base)?;
    let mut cmd = Command::new(&program);
    cmd.args(args)
        .current_dir("/")
        .env_clear()
        .envs(
            base.iter()
                .filter(|(k, _)| {
                    let k = k.to_string_lossy();
                    !k.starts_with("GIT_") && !GH_DROP_ENV.contains(&k.as_ref())
                })
                .map(|(k, v)| (k, v)),
        )
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_SPINNER_DISABLED", "1")
        .env("GH_PAGER", "cat")
        .env("PAGER", "cat")
        .env("NO_COLOR", "1")
        .env("CLICOLOR", "0")
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("gh could not start: {e}"))?;
    if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let data = data.to_vec();
        // Detached: a child that never reads its input must not hold the call.
        std::thread::spawn(move || {
            let _ = pipe.write_all(&data);
        });
    }
    let group = rustix::process::Pid::from_child(&child);
    let out = mon_apply::drain(child.stdout.take());
    let err = mon_apply::drain(child.stderr.take());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait());
    });
    let status = match rx.recv_timeout(cfg.timeout) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => return Err(format!("gh could not be waited for: {e}")),
        Err(_) => {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            let _ = rx.recv_timeout(Duration::from_secs(2));
            return Err(format!(
                "gh ran over {} s and was stopped",
                cfg.timeout.as_secs()
            ));
        }
    };
    let stdout = String::from_utf8_lossy(&mon_apply::collect(out)).into_owned();
    if status.success() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&mon_apply::collect(err)).into_owned();
    Err(clean(&format!("gh exited with {status}: {stderr}")))
}

/// What GitHub says of the run's pull request: `Some(true)` when it was merged or closed,
/// `Some(false)` when it is open, `None` when there is none or gh could not tell (the branch is
/// then kept: a lost connection never starts a second pull request).
pub fn gh_state(cfg: &PrConfig, run: &PrRun) -> Option<bool> {
    let url = run.url.as_deref()?;
    cfg.github.as_ref()?;
    let out = gh(
        cfg,
        &["pr", "view", url, "--json", "state", "--jq", ".state"],
        None,
    )
    .ok()?;
    match out.trim() {
        "OPEN" => Some(false),
        "MERGED" | "CLOSED" => Some(true),
        _ => None,
    }
}

/// The gh program when gh is signed in to github.com (`gh auth status`), for the one retry of a
/// refused push with gh's credentials (D-WS2-9). `None` off GitHub, without gh, or signed out.
fn gh_signed_in(cfg: &PrConfig) -> Option<PathBuf> {
    cfg.github.as_ref()?;
    let program = gh_program(cfg, &gh_base_env(cfg)).ok()?;
    gh(cfg, &["auth", "status", "--hostname", GITHUB_HOST], None).ok()?;
    Some(program)
}

/// The pull request address gh printed for `repo`: its last line, exactly
/// `https://github.com/<owner>/<name>/pull/<number>` (owner and name in any case).
fn pr_url(out: &str, repo: &GhRepo) -> Option<String> {
    let line = out.lines().rev().find(|l| !l.trim().is_empty())?.trim();
    let rest = line.strip_prefix("https://github.com/")?;
    let mut parts = rest.split('/');
    let (owner, name, pull, number) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let ok = parts.next().is_none()
        && owner.eq_ignore_ascii_case(&repo.owner)
        && name.eq_ignore_ascii_case(&repo.name)
        && pull == "pull"
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit());
    ok.then(|| line.to_owned())
}

// ---------------------------------------------------------------- templates

/// The pull request's fixed title.
pub fn pr_title(n: u32) -> String {
    format!("Team monitor rule proposals (vr-ide run {n})")
}

/// Model text as an indented Markdown block: every line starts with four spaces, so nothing in
/// it renders as markup, links, mentions or a heading (data, never part of the template).
fn quoted(text: &str, max: usize) -> String {
    let cut: String = text.chars().take(max).collect();
    let mut out = String::new();
    for line in cut.split('\n') {
        let line: String = line
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        out.push_str("    ");
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// A target path in backticks (a backtick in it is replaced: it cannot end the code span).
fn path_span(t: &str) -> String {
    format!("`{}`", t.replace('`', "'"))
}

/// Lines added and removed per target, counted from the validated edits.
fn diff_summary(p: &Proposal) -> String {
    let mut per: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for e in &p.edits {
        let c = per.entry(e.target.as_str()).or_default();
        c.0 += e.new.split('\n').count();
        c.1 += e.old.split('\n').count();
    }
    per.iter()
        .map(|(t, (a, r))| format!("{} (+{a} −{r})", path_span(t)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The pull request body: vr-ide's fixed text, then one section per commit of the run's
/// branch with the validated diff summary; model text only in indented blocks; a safety-flagged
/// proposal is named. Bounded to [`BODY_MAX`].
pub fn pr_body(file: &MonitorFile, run: &PrRun, plugin_branch: &str) -> String {
    let mut body = format!(
        "Rule proposals from the vr-ide team monitor for one team run, one commit each, added \
         as vr-ide accepts them. vr-ide checked every edit (exact text replacements in \
         `skills/` and `agents/` Markdown, size caps, no secrets, no names from the watched \
         project) and ran `{CHECK_SCRIPT}` on each commit when the repository has it. Review \
         and merge here: vr-ide never pushes to `{}` and never force-pushes.\n\n\
         Text written by the monitor model is quoted in indented blocks, as data.\n",
        plugin_branch.replace('`', "'")
    );
    for c in &run.commits {
        let mut part = String::new();
        if let Some(of) = &c.revert_of {
            part.push_str(&format!(
                "\n### Revert of {} · commit {}\n\nReverts {} on your request in the Monitor view.\n",
                c.proposal.replace(['\n', '`'], " "),
                short(&c.commit),
                short(of)
            ));
        } else if let Some(p) = file
            .proposals
            .iter()
            .find(|p| p.proposal.id == c.proposal)
            .map(|p| &p.proposal)
        {
            part.push_str(&format!(
                "\n### {} · commit {}{}\n\nFiles: {}\n",
                p.id.replace(['\n', '`'], " "),
                short(&c.commit),
                if c.reverted_by.is_some() {
                    " (reverted)"
                } else {
                    ""
                },
                diff_summary(p)
            ));
            if p.safety {
                part.push_str("\n**Safety:** this edit removes or changes a safety rule.\n");
            }
            part.push('\n');
            part.push_str(&quoted(&p.changes_row.change, QUOTE_MAX));
        }
        if body.chars().count() + part.chars().count() > BODY_MAX {
            body.push_str("\nMore commits are on the branch.\n");
            break;
        }
        body.push_str(&part);
    }
    body
}

/// The commit message: the proposal id and the first line of its validated commit message,
/// then vr-ide's fixed lines (the cited findings, the check, the safety flag, the files).
pub fn commit_message(p: &Proposal) -> String {
    let subject: String = p
        .commit_message
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(72)
        .collect();
    let mut m = format!(
        "{}: {}\n\nProposed by the vr-ide team monitor (findings {}); vr-ide validated the \
         edits and ran {CHECK_SCRIPT} on this commit when present.\n",
        p.id,
        subject.trim(),
        p.findings.join(", ")
    );
    if p.safety {
        m.push_str("\nSafety: this edit removes or changes a safety rule.\n");
    }
    m.push_str(&format!("\nFiles: {}\n", p.targets.join(", ")));
    m
}

fn revert_message(id: &str, commit: &str) -> String {
    format!(
        "Revert {id}\n\nThis reverts commit {commit}, on the user's request in the vr-ide \
         Monitor view.\n"
    )
}

// ---------------------------------------------------------------- the branch

/// Where the next commit of a run goes.
enum Base {
    /// The run's open branch and its head.
    Run(PrRun, Oid),
    /// A new branch on `origin/<branch>` fetched now.
    New(Oid),
}

impl Base {
    fn commit(&self) -> &Oid {
        match self {
            Base::Run(_, h) | Base::New(h) => h,
        }
    }
}

/// Puts `branch` back on `head` when it holds one commit more that no record names (a commit
/// made just before an interruption, never pushed: it is dropped and its proposal waits
/// again); recreates it when it was removed by hand. Anything else is refused, and so is a
/// branch on a commit of `recorded` (the run's commits in the store): a recorded commit may be
/// pushed and is never dropped.
fn repair_branch(
    work: &WorkClone,
    branch: &str,
    head: &Oid,
    recorded: &[PrCommit],
) -> Result<(), String> {
    match work.branch_oid(branch).map_err(|e| e.to_string())? {
        Some(at) if &at == head => Ok(()),
        Some(at) if recorded.iter().any(|c| c.commit == at.as_str()) => Err(format!(
            "{branch} is at {at}, a recorded commit of its run, not {head}; it is left as it is"
        )),
        Some(at) => {
            if work.parent(&at).ok().flatten().as_ref() == Some(head) {
                work.set_rules_branch(branch, head, Some(&at))
                    .map_err(|e| e.to_string())
            } else {
                Err(format!(
                    "{branch} is at {at}, not {head}; it is left as it is"
                ))
            }
        }
        None => work
            .set_rules_branch(branch, head, None)
            .map_err(|e| e.to_string()),
    }
}

/// The base of the next commit of `run`: its open branch (when GitHub does not say the pull
/// request was merged or closed; one that was is closed in the store here), else
/// `origin/<branch>` fetched now.
fn current(
    cfg: &PrConfig,
    store: &Mutex<MonitorStore>,
    run: &str,
    work: &WorkClone,
) -> Result<Base, String> {
    let open = lock(store).data().pr.open_run(run).cloned();
    if let Some(r) = open {
        if gh_state(cfg, &r) != Some(true) {
            let head = Oid::new(&r.head).map_err(|e| e.to_string())?;
            repair_branch(work, &r.branch, &head, &r.commits)?;
            return Ok(Base::Run(r, head));
        }
        update(store, |f| {
            if let Some(x) = f.pr.runs.iter_mut().find(|x| x.n == r.n) {
                x.state = PrRunState::Closed;
            }
        })
        .map_err(|e| e.to_string())?;
    }
    let tip = work.fetch().map_err(|e| e.to_string())?;
    Ok(Base::New(tip))
}

/// Branch numbers looked at past the store's floor before a new run gives up.
const NUMBER_TRIES: u32 = 64;

/// The lowest number a new run's branch may take: past every MR and run number of the store.
fn number_floor(f: &MonitorFile) -> u32 {
    f.seq
        .mr
        .max(f.mrs.iter().map(|m| m.n).max().unwrap_or(0))
        .max(f.pr.runs.iter().map(|r| r.n).max().unwrap_or(0))
        .saturating_add(1)
}

/// The number of a new run's branch from `floor` on: skips a branch of that name left in the
/// work clone, one the plugin repository already has (`on_origin`: another machine, an
/// earlier work clone, a reset store) and a name equal to the plugin branch. Runs git, so the
/// caller holds no store lock. `None` when no number in [`NUMBER_TRIES`] is free.
fn next_number(
    floor: u32,
    work: &WorkClone,
    plugin_branch: &str,
    on_origin: &[String],
) -> Option<u32> {
    (0..NUMBER_TRIES)
        .map(|i| floor.saturating_add(i))
        .find(|n| {
            let name = format!("{RULES_BRANCH_PREFIX}{n}");
            name != plugin_branch
                && !on_origin.contains(&name)
                && matches!(work.branch_oid(&name), Ok(None))
        })
}

/// Reads `targets` of `at` from the work clone.
fn load(work: &WorkClone, at: &Oid, targets: &[String]) -> Result<TreeBase, String> {
    TreeBase::load(work, at, targets).map_err(|e| e.to_string())
}

/// The base the next commit of `run` lands on, read for `proposal`'s targets, and the
/// validation of `proposal` on it with destination D1: the check before the confirm dialog,
/// so the dialog's blobs are the ones the commit replaces. Refused under [`NO_RUN`]: the run's
/// branch is not known, and a new one would be a second branch of the same team run.
pub fn validate_for_pr(
    cfg: &PrConfig,
    store: &Mutex<MonitorStore>,
    run: &str,
    proposal: &Proposal,
    ctx: &ProposalContext<'_>,
    lang: Lang,
) -> Result<Result<Validated, Reject>, String> {
    if run == NO_RUN {
        return Err(no_run(lang, &proposal.id));
    }
    let _held = lock(&WORK_LOCK);
    let work = mon_apply::open_work(&cfg.work).map_err(|kind| {
        mon_apply::Notice {
            proposal: proposal.id.clone(),
            kind,
        }
        .text(lang)
    })?;
    let base = current(cfg, store, run, &work)?;
    let tree = load(&work, base.commit(), &proposal.targets)?;
    let ctx = ProposalContext {
        destination: Destination::Repo,
        ..*ctx
    };
    Ok(mon_validate::validate_proposal(proposal, &tree, &ctx))
}

/// A refusal that means the target's text changed under the proposal (the proposal is
/// `stale`), not that the proposal itself is wrong.
fn target_changed(r: &Reject) -> bool {
    matches!(
        r,
        Reject::NotInBase(_) | Reject::OldNotOnce { .. } | Reject::Overlap(_)
    )
}

// ---------------------------------------------------------------- commit

/// One commit or revert job's inputs.
pub struct PrJob<'a> {
    pub cfg: &'a PrConfig,
    pub store: &'a Mutex<MonitorStore>,
    /// The team run's key ([`run_key`]).
    pub run: &'a str,
    /// The plugin's check (`mon_apply::PluginCheck` in production).
    pub gate: &'a dyn Gates,
    /// Absolute folder for the check's temporary checkout (`<state>/team`).
    pub scratch: &'a Path,
    pub lang: Lang,
    /// Set when vr-ide quits: nothing more is started after the step that runs.
    pub cancel: &'a AtomicBool,
}

/// How a commit was asked for.
pub enum How<'a> {
    /// The monitor thread, for a proposal vr-ide accepted: validated again on the branch.
    Auto(ProposalContext<'a>),
    /// The confirm dialog's Approve: bound to exactly what the dialog showed.
    Approved(&'a UserApproval, ProposalContext<'a>),
}

/// Commits `id` (claimed `applying` by the caller) on its run's branch, checks it, moves the
/// branch, records it (`in PR`), pushes it and opens the pull request on the first push. Every
/// end that commits nothing gives the proposal its state back (`waiting`, `stale` or
/// `gate-failed`) with one notice.
pub fn commit(job: &PrJob<'_>, id: &str, how: How<'_>) -> Vec<PrNote> {
    let lang = job.lang;
    let stored = {
        let g = lock(job.store);
        g.data()
            .proposals
            .iter()
            .find(|p| p.proposal.id == id && p.state == ProposalState::Applying)
            .map(|p| p.proposal.clone())
    };
    let Some(stored) = stored else {
        return vec![warn(i18n::tf(lang, "mon_pr.gone", &[("id", &id)]))];
    };
    let back = |to: ProposalState| {
        let _ = update(job.store, |f| set_state(f, id, ProposalState::Applying, to));
    };
    if job.run == NO_RUN {
        back(ProposalState::Waiting);
        return vec![warn(no_run(lang, id))];
    }
    let refused = |error: &str| {
        back(ProposalState::Waiting);
        vec![warn(i18n::tf(
            lang,
            "mon_pr.not_committed",
            &[("id", &id), ("error", &clean(error))],
        ))]
    };
    let _held = lock(&WORK_LOCK);
    let work = match mon_apply::open_work(&job.cfg.work) {
        Ok(w) => w,
        Err(kind) => {
            back(ProposalState::Waiting);
            return vec![warn(
                mon_apply::Notice {
                    proposal: id.to_owned(),
                    kind,
                }
                .text(lang),
            )];
        }
    };
    let base = match current(job.cfg, job.store, job.run, &work) {
        Ok(b) => b,
        Err(e) => return refused(&e),
    };
    let tree = match load(&work, base.commit(), &stored.targets) {
        Ok(t) => t,
        Err(e) => return refused(&e),
    };
    let stale = |targets: String| {
        back(ProposalState::Stale);
        vec![warn(i18n::tf(
            lang,
            "mon_pr.stale",
            &[("id", &id), ("targets", &targets)],
        ))]
    };
    // AC-M3: an automatic commit stops when monitoring is switched off on the way (it stays
    // taken: the user's approve commits it); an approved one is the user's own request.
    let auto = matches!(how, How::Auto(_));
    let switched_off = || {
        back(ProposalState::Waiting);
        vec![warn(i18n::tf(lang, "mon_pr.switched_off", &[("id", &id)]))]
    };
    let v = match how {
        How::Auto(ctx) => {
            let ctx = ProposalContext {
                destination: Destination::Repo,
                ..ctx
            };
            match mon_validate::validate_proposal(&stored, &tree, &ctx) {
                Ok(v) => v,
                Err(r) if target_changed(&r) => return stale(r.to_string()),
                Err(r) => return refused(&r.to_string()),
            }
        }
        How::Approved(approval, ctx) => {
            if approval.destination() != Destination::Repo {
                return refused("the approval is for a user-level override");
            }
            match mon_validate::check_approval(approval, &stored, &tree, &ctx) {
                Ok(v) => v,
                Err(ApprovalError::Stale(t)) => return stale(t.join(", ")),
                Err(e) => return refused(&e.to_string()),
            }
        }
    };
    if let Some(error) = mon_apply::not_text(&v) {
        return refused(&error);
    }
    if job.cancel.load(Ordering::SeqCst) {
        return refused("vr-ide is quitting");
    }
    let files: Vec<(String, Vec<u8>)> = v
        .files
        .iter()
        .map(|(t, f)| (t.clone(), f.post.clone().into_bytes()))
        .collect();
    let commit = match work.commit_files(base.commit(), &files, &commit_message(&v.proposal)) {
        Ok(c) => c,
        Err(e) => return refused(&e.to_string()),
    };
    let gate = match mon_apply::run_gate(&work, job.gate, job.scratch, &commit) {
        Ok(g) => g,
        Err(e) => return refused(&e.to_string()),
    };
    if !gate.passed {
        let tail = gate.tail;
        let _ = update(job.store, |f| {
            set_state(f, id, ProposalState::Applying, ProposalState::GateFailed);
            f.pr.gate_logs.insert(id.to_owned(), tail.clone());
        });
        return vec![warn(i18n::tf(lang, "mon_pr.gate_failed", &[("id", &id)]))];
    }
    if auto && !lock(job.store).data().state.on {
        return switched_off();
    }
    let (n, branch, old) = match &base {
        Base::Run(r, head) => (r.n, r.branch.clone(), Some(head.clone())),
        Base::New(_) => {
            let on_origin = match work.remote_rules_branches() {
                Ok(names) => names,
                Err(e) => return refused(&e.to_string()),
            };
            let floor = number_floor(lock(job.store).data());
            let Some(n) = next_number(floor, &work, &job.cfg.work.branch, &on_origin) else {
                return refused(&format!(
                    "no free {RULES_BRANCH_PREFIX}<n> branch from {floor} on"
                ));
            };
            (n, format!("{RULES_BRANCH_PREFIX}{n}"), None)
        }
    };
    if let Err(e) = work.set_rules_branch(&branch, &commit, old.as_ref()) {
        return refused(&e.to_string());
    }
    // Puts the branch back where it was: nothing unrecorded is ever pushed.
    let undo_branch = || {
        let undo = match &old {
            Some(o) => work.set_rules_branch(&branch, o, Some(&commit)),
            None => work.delete_rules_branch(&branch, &commit),
        };
        if let Err(u) = undo {
            tracing::warn!("monitor: {branch} keeps an unrecorded commit: {u}");
        }
    };
    let entry = PrCommit {
        proposal: id.to_owned(),
        commit: commit.to_string(),
        revert_of: None,
        reverted_by: None,
    };
    // Read in the same write as the record, the last step before the push.
    let mut off = false;
    let written = update(job.store, |f| {
        off = auto && !f.state.on;
        if off {
            return;
        }
        if !f.pr.runs.iter().any(|r| r.n == n) {
            f.seq.mr = f.seq.mr.max(n);
            f.pr.runs.push(PrRun {
                n,
                run: job.run.to_owned(),
                branch: branch.clone(),
                head: commit.to_string(),
                state: PrRunState::Open,
                push: PushState::Untried,
                url: None,
                pr_refused: false,
                commits: Vec::new(),
            });
        }
        if let Some(r) = f.pr.runs.iter_mut().find(|r| r.n == n) {
            r.head = commit.to_string();
            if !r.commits.iter().any(|c| c.commit == entry.commit) {
                r.commits.push(entry.clone());
            }
        }
        f.pr.gate_logs.remove(id);
        // The record keeps the body validated on this branch (its blobs and hash match the
        // commit), unless another writer replaced the body meanwhile.
        if let Some(r) = f
            .proposals
            .iter_mut()
            .find(|p| p.proposal.id == id && p.state == ProposalState::Applying)
            && r.proposal == stored
        {
            r.proposal = v.proposal.clone();
        }
        set_state(f, id, ProposalState::Applying, ProposalState::InPr);
    });
    if written.is_ok() && off {
        undo_branch();
        return switched_off();
    }
    if let Err(e) = written {
        undo_branch();
        back(ProposalState::Waiting);
        return vec![warn(i18n::tf(
            lang,
            "mon_pr.store_failed",
            &[("error", &e.to_string())],
        ))];
    }
    let mut notes = vec![info(i18n::tf(
        lang,
        "mon_pr.committed",
        &[
            ("id", &id),
            ("branch", &branch),
            ("commit", &short(commit.as_str())),
        ],
    ))];
    publish(job, &work, n, &mut notes);
    notes
}

/// Pushes run `n`'s branch (unless a push was refused before: then the commit stays local) and
/// opens its pull request on the first push, or refreshes the body of the one it has.
fn publish(job: &PrJob<'_>, work: &WorkClone, n: u32, notes: &mut Vec<PrNote>) {
    let lang = job.lang;
    let run_of = || {
        lock(job.store)
            .data()
            .pr
            .runs
            .iter()
            .find(|r| r.n == n)
            .cloned()
    };
    let Some(run) = run_of() else {
        return;
    };
    if run.push == PushState::Refused {
        notes.push(info(i18n::tf(
            lang,
            "mon_pr.kept_local",
            &[("branch", &run.branch)],
        )));
        return;
    }
    if job.cancel.load(Ordering::SeqCst) {
        return;
    }
    let mut pushed = work.push_rules_branch(&run.branch);
    // D-WS2-9: gh signed in counts as access. A push the user's helper could not make (not one
    // the remote's history rejected) is tried once more with gh's credentials, for this call
    // only.
    if matches!(pushed, Err(WriteError::Failed { .. }))
        && !job.cancel.load(Ordering::SeqCst)
        && let Some(program) = gh_signed_in(job.cfg)
    {
        pushed = work.push_rules_branch_via_gh(&run.branch, &program);
    }
    let state = if pushed.is_ok() {
        PushState::Pushed
    } else {
        PushState::Refused
    };
    let _ = update(job.store, |f| {
        if let Some(r) = f.pr.runs.iter_mut().find(|r| r.n == n) {
            r.push = state;
        }
    });
    match pushed {
        Ok(()) => {}
        Err(WriteError::PushRejected(e)) => {
            notes.push(warn(i18n::tf(
                lang,
                "mon_pr.push_rejected",
                &[("branch", &run.branch), ("error", &clean(&e))],
            )));
            return;
        }
        Err(e) => {
            notes.push(warn(no_access(job, &run, &e.to_string())));
            return;
        }
    }
    let Some(repo) = &job.cfg.github else {
        if run.commits.len() == 1 {
            notes.push(info(i18n::tf(
                lang,
                "mon_pr.branch_only",
                &[("branch", &run.branch)],
            )));
        }
        return;
    };
    let body = {
        let g = lock(job.store);
        pr_body(g.data(), &run, &job.cfg.work.branch)
    };
    if let Some(url) = &run.url {
        if let Err(e) = gh(
            job.cfg,
            &["pr", "edit", url, "--body-file", "-"],
            Some(body.as_bytes()),
        ) {
            tracing::warn!("monitor: the body of {url} was not updated: {e}");
        }
        notes.push(info(i18n::tf(
            lang,
            "mon_pr.pushed",
            &[("branch", &run.branch), ("url", url)],
        )));
        return;
    }
    if run.pr_refused {
        // Opening the pull request failed before (its notice gave the command): say the branch
        // moved, without trying gh again.
        notes.push(info(i18n::tf(
            lang,
            "mon_pr.pushed_branch",
            &[("branch", &run.branch)],
        )));
        return;
    }
    let repo_arg = repo.repo_arg();
    let title = pr_title(run.n);
    let made = gh(
        job.cfg,
        &[
            "pr",
            "create",
            "--repo",
            &repo_arg,
            "--base",
            &job.cfg.work.branch,
            "--head",
            &run.branch,
            "--title",
            &title,
            "--body-file",
            "-",
        ],
        Some(body.as_bytes()),
    )
    .and_then(|out| {
        pr_url(&out, repo).ok_or_else(|| "gh printed no pull request address".to_owned())
    });
    let _ = update(job.store, |f| {
        if let Some(r) = f.pr.runs.iter_mut().find(|r| r.n == n) {
            match &made {
                Ok(url) => r.url = Some(url.clone()),
                Err(_) => r.pr_refused = true,
            }
        }
    });
    match made {
        Ok(url) => notes.push(info(i18n::tf(
            lang,
            "mon_pr.opened",
            &[("branch", &run.branch), ("url", &url)],
        ))),
        Err(e) => notes.push(warn(i18n::tf(
            lang,
            "mon_pr.pr_failed",
            &[
                ("branch", &run.branch),
                ("error", &clean(&e)),
                ("command", &pr_command(job.cfg, &run.branch)),
            ],
        ))),
    }
}

/// `gh pr create …` for the branch, as the user would type it (empty without GitHub).
fn pr_command(cfg: &PrConfig, branch: &str) -> String {
    match &cfg.github {
        Some(repo) => format!(
            "gh pr create --repo {} --base {} --head {} --fill",
            shell_quote(&repo.repo_arg()),
            shell_quote(&cfg.work.branch),
            shell_quote(branch)
        ),
        None => String::new(),
    }
}

/// The one notice of a refused push (AC-M3): the commits stay on the local branch, with the
/// commands that publish it by hand.
fn no_access(job: &PrJob<'_>, run: &PrRun, error: &str) -> String {
    let refspec = format!("{0}:{0}", run.branch);
    let push = format!(
        "git -C {} push {} {}",
        shell_quote(&job.cfg.work.dir.display().to_string()),
        shell_quote(&job.cfg.work.repo),
        shell_quote(&refspec)
    );
    let pr = pr_command(job.cfg, &run.branch);
    let error = clean(error);
    let args: [(&str, &dyn std::fmt::Display); 4] = [
        ("branch", &run.branch),
        ("error", &error),
        ("push", &push),
        ("pr", &pr),
    ];
    if pr.is_empty() {
        i18n::tf(job.lang, "mon_pr.no_access_branch", &args)
    } else {
        i18n::tf(job.lang, "mon_pr.no_access", &args)
    }
}

// ---------------------------------------------------------------- revert

/// What a reverted proposal becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Then {
    /// `r`: rejected, with the user's reason (the next draft sees it).
    Reject(Option<String>),
    /// `d`: waiting again (never taken by the automatic commit again), to become an override.
    Unpublish,
}

/// `r` / `d` on a proposal `in PR` (AC-M4): a commit on its branch that puts its files back as
/// they were before its commit, checked and pushed like any commit; then `then`. Refused, with
/// nothing changed, when its pull request was merged or closed, or a later live commit of the
/// branch touches the same files (revert that one first).
pub fn revert(job: &PrJob<'_>, id: &str, then: &Then) -> Result<Vec<PrNote>, String> {
    let lang = job.lang;
    // The work clone first, then the run from the store: a commit of the PR lane holds the
    // clone until it has moved, recorded and pushed its branch, so the head and the later
    // commits read below are the ones the revert builds on (the lane and a revert never
    // overlap).
    let _clone = lock(&WORK_LOCK);
    let (run, held, stored, later) = {
        let g = lock(job.store);
        let f = g.data();
        let Some(r) = f
            .proposals
            .iter()
            .find(|p| p.proposal.id == id && p.state == ProposalState::InPr)
        else {
            return Err(i18n::tf(lang, "mon_pr.not_in_pr", &[("id", &id)]));
        };
        let Some((run, c)) = f.pr.holding(id) else {
            return Err(i18n::tf(lang, "mon_pr.not_in_pr", &[("id", &id)]));
        };
        let at = run
            .commits
            .iter()
            .position(|x| x.commit == c.commit)
            .unwrap_or(run.commits.len());
        let targets = &r.proposal.targets;
        let later: Vec<String> = run.commits[at + 1..]
            .iter()
            .filter(|x| x.revert_of.is_none() && x.reverted_by.is_none())
            .filter(|x| {
                f.proposals
                    .iter()
                    .find(|p| p.proposal.id == x.proposal)
                    .is_some_and(|p| p.proposal.targets.iter().any(|t| targets.contains(t)))
            })
            .map(|x| x.proposal.clone())
            .collect();
        (run.clone(), c.clone(), r.proposal.clone(), later)
    };
    let closed = || {
        i18n::tf(
            lang,
            "mon_pr.revert_closed",
            &[("id", &id), ("branch", &run.branch)],
        )
    };
    if run.state == PrRunState::Closed {
        return Err(closed());
    }
    if !later.is_empty() {
        return Err(i18n::tf(
            lang,
            "mon_pr.revert_later",
            &[("id", &id), ("later", &later.join(", "))],
        ));
    }
    let failed = |error: &str| {
        i18n::tf(
            lang,
            "mon_pr.revert_failed",
            &[("id", &id), ("error", &clean(error))],
        )
    };
    let work = mon_apply::open_work(&job.cfg.work).map_err(|kind| {
        mon_apply::Notice {
            proposal: id.to_owned(),
            kind,
        }
        .text(lang)
    })?;
    if gh_state(job.cfg, &run) == Some(true) {
        let _ = update(job.store, |f| {
            if let Some(x) = f.pr.runs.iter_mut().find(|x| x.n == run.n) {
                x.state = PrRunState::Closed;
            }
        });
        return Err(closed());
    }
    let head = Oid::new(&run.head).map_err(|e| failed(&e.to_string()))?;
    repair_branch(&work, &run.branch, &head, &run.commits).map_err(|e| failed(&e))?;
    let commit = Oid::new(&held.commit).map_err(|e| failed(&e.to_string()))?;
    let parent = work
        .parent(&commit)
        .map_err(|e| failed(&e.to_string()))?
        .ok_or_else(|| failed("the commit has no parent"))?;
    let before = load(&work, &parent, &stored.targets).map_err(|e| failed(&e))?;
    let mut files = Vec::new();
    for t in &stored.targets {
        let f = before
            .file(t)
            .ok_or_else(|| failed(&format!("{t} is not in {parent}")))?;
        files.push((t.clone(), f.text.into_bytes()));
    }
    if job.cancel.load(Ordering::SeqCst) {
        return Err(failed("vr-ide is quitting"));
    }
    let rc = work
        .commit_files(&head, &files, &revert_message(id, &held.commit))
        .map_err(|e| failed(&e.to_string()))?;
    let gate = mon_apply::run_gate(&work, job.gate, job.scratch, &rc)
        .map_err(|e| failed(&e.to_string()))?;
    if !gate.passed {
        return Err(failed(&format!("{CHECK_SCRIPT} failed: {}", gate.tail)));
    }
    work.set_rules_branch(&run.branch, &rc, Some(&head))
        .map_err(|e| failed(&e.to_string()))?;
    let entry = PrCommit {
        proposal: id.to_owned(),
        commit: rc.to_string(),
        revert_of: Some(held.commit.clone()),
        reverted_by: None,
    };
    let written = update(job.store, |f| {
        if let Some(r) = f.pr.runs.iter_mut().find(|r| r.n == run.n) {
            r.head = rc.to_string();
            if let Some(c) = r.commits.iter_mut().find(|c| c.commit == held.commit) {
                c.reverted_by = Some(rc.to_string());
            }
            if !r.commits.iter().any(|c| c.commit == entry.commit) {
                r.commits.push(entry.clone());
            }
        }
        if let Some(p) = f
            .proposals
            .iter_mut()
            .find(|p| p.proposal.id == id && p.state == ProposalState::InPr)
        {
            match then {
                Then::Reject(reason) => {
                    p.state = ProposalState::Rejected;
                    p.reject_reason = reason.clone();
                }
                Then::Unpublish => p.state = ProposalState::Waiting,
            }
        }
        if *then == Then::Unpublish {
            mark_tried(f, id);
        }
    });
    if let Err(e) = written {
        if let Err(u) = work.set_rules_branch(&run.branch, &head, Some(&rc)) {
            tracing::warn!("monitor: {} keeps an unrecorded revert: {u}", run.branch);
        }
        return Err(i18n::tf(
            lang,
            "mon_pr.store_failed",
            &[("error", &e.to_string())],
        ));
    }
    let mut notes = vec![info(i18n::tf(
        lang,
        "mon_pr.reverted",
        &[
            ("id", &id),
            ("branch", &run.branch),
            ("commit", &short(rc.as_str())),
        ],
    ))];
    publish(job, &work, run.n, &mut notes);
    Ok(notes)
}

#[cfg(test)]
#[path = "mon_pr_tests.rs"]
mod tests;
