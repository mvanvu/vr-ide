//! Task git lifecycle (plan "Git writes", SEC-O1, SEC-O3): a task gets its own worktree on its
//! own branch, and that branch holds only the files its row names.
//!
//! - start: `<repo>/.claude/worktrees/<id>` on a new branch `team/<id>` from the main branch
//!   (`master`), made through `vr-git-write` (the only git write path); the row then becomes
//!   `in progress` with its worktree, branch, base commit and start time recorded through the
//!   board store. A recording refused before anything was written takes the new worktree and
//!   branch back; a clean leftover of an interrupted start (on `team/<id>` at the main commit,
//!   no changes) is adopted instead of failing.
//! - commit: the worktree must be on `team/<id>` with its tip at the last recorded commit (or
//!   the base), so no commit made outside commit_task rides along; then the files changed in it
//!   AND matched by the row's normalized `files` globs are committed by name, every other
//!   changed file is reported and never added, and the new commit replaces the row's commit
//!   (its verdict cleared: a verdict binds to the commit it was given for). A row whose Files
//!   cell did not parse, or names no file, cannot commit.
//! - branch scope: [`TaskGit::branch_scope_ok`] checks every file of `base..tip` against the
//!   globs; P2-8b calls it before a merge.
//! - The worker that runs in the worktree is bound to it: [`Started::worker_role`] is the role
//!   its session token is issued for, and [`bind_worker`] is the spawner's half of the mcp
//!   `bind_root` contract (P2-12a calls it once per token, right after the spawn returns).
//!
//! Git work runs outside the store's lock; the row is checked again before the result is
//! recorded, so a row that changed meanwhile is refused rather than overwritten. A commit the
//! board could not record is named in the error and recorded by the next commit_task call.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use vr_git_write::{Branch, GitWriter, MainBranch, Oid, Options, WriteError};

use super::board::{Board, Row, Status, valid_id};
use super::mcp::{Agent, McpServer, Role, Token};
use super::store::{BoardStore, StoreError};

/// The branch new task worktrees start from.
pub const MAIN_BRANCH: &str = "master";

/// Paths one result lists at most (the rest are counted).
const MAX_LISTED: usize = 200;

/// Why a lifecycle step did not happen. Nothing was changed unless the text says so.
#[derive(Debug)]
pub enum LifecycleError {
    /// The row or its state does not allow the step.
    Refused(String),
    /// The git write layer refused or failed (its own validation included).
    Git(WriteError),
    /// The board store refused (revision conflict, read-only, ...).
    Store(StoreError),
    /// A failure reported by the caller's board access, with the board revision when known.
    Board { text: String, revision: Option<u64> },
    /// The commit was made but the board did not take it; the next commit_task records it.
    Unrecorded {
        id: String,
        commit: String,
        files: Vec<String>,
        cause: String,
    },
}

impl fmt::Display for LifecycleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LifecycleError::Refused(t) => write!(f, "refused: {t}"),
            LifecycleError::Git(e) => write!(f, "git: {e}"),
            LifecycleError::Store(e) => write!(f, "board: {e}"),
            LifecycleError::Board { text, .. } => f.write_str(text),
            LifecycleError::Unrecorded {
                id,
                commit,
                files,
                cause,
            } => write!(
                f,
                "committed {commit} for {id} ({}) but the board could not record it: {cause}; \
                 call commit_task for {id} again once the board takes writes and it is recorded",
                listed(files)
            ),
        }
    }
}

impl From<WriteError> for LifecycleError {
    fn from(e: WriteError) -> Self {
        LifecycleError::Git(e)
    }
}

impl From<StoreError> for LifecycleError {
    fn from(e: StoreError) -> Self {
        LifecycleError::Store(e)
    }
}

pub type Result<T> = std::result::Result<T, LifecycleError>;

fn refuse<T>(text: impl Into<String>) -> Result<T> {
    Err(LifecycleError::Refused(text.into()))
}

/// Whether the error is known to come before the store wrote anything (so an undo is safe).
fn before_any_write(e: &LifecycleError) -> bool {
    match e {
        LifecycleError::Refused(_) | LifecycleError::Board { .. } => true,
        LifecycleError::Store(s) => matches!(
            s,
            StoreError::Stale { .. }
                | StoreError::Diverged { .. }
                | StoreError::ReadOnly
                | StoreError::NoBoard
                | StoreError::BadFeature(_)
        ),
        _ => false,
    }
}

/// Access to one board's store for the length of a call (the tools keep stores behind a lock).
pub trait Boards {
    fn with_board<T>(&self, f: impl FnOnce(&mut BoardStore) -> Result<T>) -> Result<T>;
}

impl Boards for Mutex<BoardStore> {
    fn with_board<T>(&self, f: impl FnOnce(&mut BoardStore) -> Result<T>) -> Result<T> {
        let mut s = self.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut s)
    }
}

/// A task that got its worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
    pub id: String,
    /// `<repo>/.claude/worktrees/<id>` (absolute, from the canonical repo root).
    pub worktree: PathBuf,
    pub branch: String,
    /// The main branch commit the branch starts from.
    pub base: String,
    /// The board revision that records it.
    pub revision: u64,
    /// A leftover of an interrupted start was taken over instead of a new worktree.
    pub adopted: bool,
}

impl Started {
    /// The role the session token of the worker running as plugin agent `agent` (`developer`,
    /// `reviewer`, `qc`) is issued for: bound to this task and worktree, with budgets of its own
    /// (review_P2-7 F4).
    pub fn worker_role(&self, agent: Agent) -> Role {
        Role::Worker {
            task_id: self.id.clone(),
            worktree: self.worktree.clone(),
            agent,
        }
    }
}

/// A task commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Committed {
    pub id: String,
    pub commit: String,
    /// Committed files (changed and in the row's globs).
    pub files: Vec<String>,
    /// Changed files outside the row's globs: reported, never added.
    pub left_out: Vec<String>,
    /// In-scope names git cannot be given safely (newline, NUL, leading `-`), with the reason;
    /// not committed.
    pub refused: Vec<String>,
    pub revision: u64,
    /// The commit was not made by this call: a lost record or a commit made by hand (possibly
    /// with hooks skipped) was taken over; tell the reviewer.
    pub taken_over: bool,
}

/// The spawner's half of the mcp `bind_root` contract: bind `token` (issued for
/// [`Started::worker_role`]) to the worker process `pid` right after its spawn returns, before
/// anything else is done for that process, exactly once per token (`bind_root` would move the
/// grant to another pid). On a refusal the token is revoked here; the spawner stops the process.
pub fn bind_worker(server: &McpServer, token: &Token, pid: u32) -> Result<()> {
    if server.bind_root(token, pid) {
        Ok(())
    } else {
        server.revoke(token);
        refuse(format!(
            "worker process {pid} or its token is unknown; the token is revoked, stop the process"
        ))
    }
}

/// A commit made but not yet on the board.
#[derive(Debug, Clone)]
struct Pending {
    commit: String,
    files: Vec<String>,
    left_out: Vec<String>,
    refused: Vec<String>,
}

/// Git writes of task worktrees on one repo.
#[derive(Debug)]
pub struct TaskGit {
    writer: GitWriter,
    main: MainBranch,
    /// Commits made whose recording failed, by row ID (recorded on the next commit_task).
    pending: Mutex<HashMap<String, Pending>>,
}

impl TaskGit {
    /// Opens the repo whose main worktree is `repo` (absolute); `main` is the branch tasks
    /// start from.
    pub fn open(repo: &Path, main: &str, opts: Options) -> Result<TaskGit> {
        Ok(TaskGit {
            writer: GitWriter::open(repo, opts)?,
            main: MainBranch::new(main)?,
            pending: Mutex::new(HashMap::new()),
        })
    }

    /// Where task `id` has its worktree.
    pub fn worktree_of(&self, id: &str) -> PathBuf {
        self.writer.worktrees_dir().join(id)
    }

    /// The git write API (orch/merge.rs runs the merge verbs through it).
    pub(crate) fn writer(&self) -> &GitWriter {
        &self.writer
    }

    /// The branch tasks start from and merge into.
    pub(crate) fn main(&self) -> &MainBranch {
        &self.main
    }

    pub(crate) fn branch_of(id: &str) -> Result<Branch> {
        Ok(Branch::new(&format!("{}{id}", Branch::PREFIX))?)
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, HashMap<String, Pending>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A leftover worktree of an interrupted start may be taken over only when it is on its
    /// branch at the main commit with nothing changed.
    fn adoptable(&self, worktree: &Path, branch: &Branch, base: &Oid) -> Result<()> {
        let path = worktree.to_string_lossy();
        let leftover = |why: String| {
            refuse(format!(
                "a leftover worktree {path} (branch {branch}) exists and {why}; remove it \
                 (git worktree remove, git branch -d) or finish it by hand"
            ))
        };
        let (head_ref, head) = match self.writer.task_head(worktree) {
            Ok(h) => h,
            Err(e) => return leftover(format!("is not a task worktree ({e})")),
        };
        if head_ref != format!("refs/heads/{branch}") {
            return leftover(format!("is on {head_ref}"));
        }
        if head != *base {
            return leftover(format!("is at {head}, not at the main commit {base}"));
        }
        let changed = self.writer.changed_files(worktree)?;
        if !changed.is_empty() {
            return leftover(format!("has {} changed file(s)", changed.len()));
        }
        Ok(())
    }

    /// Creates the worktree and branch of row `id` and records them on the board.
    pub fn start_task(&self, boards: &impl Boards, id: &str) -> Result<Started> {
        boards.with_board(|s| {
            s.reload()?;
            startable(board_of(s)?, id).map(drop)
        })?;
        let branch = Self::branch_of(id)?;
        let worktree = self.worktree_of(id);
        let base = self.writer.branch_oid(&self.main)?;
        let adopted = match self.writer.worktree_add(&worktree, &branch, &base) {
            Ok(()) => false,
            Err(WriteError::Refused(t)) if t.ends_with("already exists") => {
                self.adoptable(&worktree, &branch, &base)?;
                true
            }
            Err(e) => return Err(e.into()),
        };

        let path = worktree.to_string_lossy().into_owned();
        let recorded = boards.with_board(|s| {
            s.reload()?;
            let index = startable(board_of(s)?, id)?;
            let at = now();
            Ok(s.update(|b| {
                let row = &mut b.rows[index];
                row.status = "in progress".to_owned();
                row.runtime.worktree = Some(path.clone());
                row.runtime.branch = Some(branch.as_str().to_owned());
                row.runtime.base = Some(base.as_str().to_owned());
                row.runtime.started_at = Some(at);
                row.runtime.commit = None;
                row.runtime.verdict = None;
            })?)
        });
        match recorded {
            Ok(revision) => Ok(Started {
                id: id.to_owned(),
                worktree,
                branch: branch.as_str().to_owned(),
                base: base.as_str().to_owned(),
                revision,
                adopted,
            }),
            Err(e) if adopted || !before_any_write(&e) => Err(LifecycleError::Refused(format!(
                "{e}; the worktree {path} and branch {branch} are kept (the board may already \
                 show part of the change); start_task adopts them once the board takes writes"
            ))),
            Err(e) => {
                // Refused before any write: take the fresh worktree and branch back.
                let undo = self
                    .writer
                    .worktree_remove(&worktree)
                    .and_then(|()| self.writer.branch_delete(&branch));
                Err(match undo {
                    Ok(()) => e,
                    Err(u) => LifecycleError::Refused(format!(
                        "{e}; the new worktree {path} and branch {branch} could not be removed: {u}"
                    )),
                })
            }
        }
    }

    /// Every file `base..tip` of row's branch brings must be in its Files globs (P2-8b calls
    /// this before a merge). Returns the tip it checked.
    pub fn branch_scope_ok(&self, row: &Row) -> Result<String> {
        if let Some(p) = files_problem(row) {
            return refuse(p);
        }
        let Some(base) = &row.runtime.base else {
            return refuse(format!("{} has no recorded base commit", row.id));
        };
        let base = Oid::new(base)?;
        let branch = Self::branch_of(&row.id)?;
        let (tip, files) = self.writer.changed_between(&base, &branch)?;
        let outside: Vec<String> = files
            .iter()
            .filter(|p| !p.to_str().is_some_and(|s| in_globs(&row.files, s)))
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if !outside.is_empty() {
            return refuse(format!(
                "branch {branch} changes files outside the Files of {} since {base}: {}",
                row.id,
                listed(&outside)
            ));
        }
        Ok(tip.as_str().to_owned())
    }

    /// Records a commit made earlier whose recording failed, when the worktree's tip is still
    /// that commit. `Ok(None)` when there is none.
    fn record_pending(&self, boards: &impl Boards, id: &str) -> Result<Option<Committed>> {
        let Some(p) = self.pending().get(id).cloned() else {
            return Ok(None);
        };
        let (_, head) = self.writer.task_head(&self.worktree_of(id))?;
        if head.as_str() != p.commit {
            self.pending().remove(id);
            return Ok(None);
        }
        let revision =
            record_commit(boards, id, &p.commit, None).map_err(|e| LifecycleError::Unrecorded {
                id: id.to_owned(),
                commit: p.commit.clone(),
                files: p.files.clone(),
                cause: e.to_string(),
            })?;
        self.pending().remove(id);
        Ok(Some(Committed {
            id: id.to_owned(),
            commit: p.commit,
            files: p.files,
            left_out: p.left_out,
            refused: p.refused,
            revision,
            taken_over: false,
        }))
    }

    /// Commits the files changed in row `id`'s worktree that its `files` globs name; the other
    /// changed files are reported and stay uncommitted. `message` defaults to `<id>: <task>`.
    pub fn commit_task(
        &self,
        boards: &impl Boards,
        id: &str,
        message: Option<&str>,
    ) -> Result<Committed> {
        let worktree = self.worktree_of(id);
        let mut row = boards.with_board(|s| {
            s.reload()?;
            committable(board_of(s)?, id, &worktree).cloned()
        })?;
        let recovered = self.record_pending(boards, id)?;
        let expected = match &recovered {
            Some(c) => c.commit.clone(),
            None => match row
                .runtime
                .commit
                .clone()
                .or_else(|| row.runtime.base.clone())
            {
                Some(oid) => oid,
                None => {
                    return refuse(format!("{id} has no recorded base commit; start it again"));
                }
            },
        };
        let branch = Self::branch_of(id)?;
        if row.runtime.branch.as_deref() != Some(branch.as_str()) {
            return refuse(format!(
                "{id} records the branch {:?}, not {branch}",
                row.runtime.branch
            ));
        }
        let (head_ref, head) = self.writer.task_head(&worktree)?;
        if head_ref != format!("refs/heads/{branch}") {
            return refuse(format!(
                "the worktree of {id} is on {head_ref}, not {branch}; nothing was committed"
            ));
        }
        let mut recovered = recovered;
        if head.as_str() != expected {
            // Review P2-8a #12: a commit whose recording was lost (vr-ide restarted after
            // `Unrecorded`, or one scoped commit made by hand) is taken over when it is exactly
            // one commit on top of the recorded one and the whole branch stays in scope.
            let foreign = |why: String| {
                refuse(format!(
                    "{branch} is at {head}, the board expects {expected}: it carries commits not \
                     made by commit_task{why}; nothing was committed"
                ))
            };
            let parents = self.writer.parents(&head)?;
            let master = self.writer.branch_oid(&self.main)?;
            // One commit on the recorded one, or the main branch merged into it (the way out of
            // a merge conflict: the merged main commit becomes the new base, so the scope stays
            // the task's own changes).
            let new_base = match parents.as_slice() {
                [p] if p.as_str() == expected => None,
                [p, m] if p.as_str() == expected && self.writer.is_ancestor(m, &master)? => {
                    Some(m.as_str().to_owned())
                }
                _ => return foreign(String::new()),
            };
            if let Some(b) = &new_base {
                row.runtime.base = Some(b.clone());
            }
            if let Err(e) = self.branch_scope_ok(&row) {
                return foreign(format!(" ({e})"));
            }
            let (_, files) = self.writer.changed_between(
                &Oid::new(new_base.as_deref().unwrap_or(&expected))?,
                &branch,
            )?;
            let files: Vec<String> = files
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            let commit = head.as_str().to_owned();
            let revision = record_commit(boards, id, &commit, new_base.as_deref())?;
            self.pending().remove(id);
            recovered = Some(Committed {
                id: id.to_owned(),
                commit,
                files,
                left_out: Vec::new(),
                refused: Vec::new(),
                revision,
                taken_over: true,
            });
        }
        self.branch_scope_ok(&row)?;

        let changed = self.writer.changed_files(&worktree)?;
        let (files, left_out, refused) = scope(&changed, &row.files);
        if files.is_empty() {
            if let Some(c) = recovered {
                return Ok(c);
            }
            let unsafe_names = if refused.is_empty() {
                String::new()
            } else {
                format!("; in scope but refused: {}", listed(&refused))
            };
            return refuse(format!(
                "no changed file of {id} is in its Files globs; changed outside them: {}{unsafe_names}",
                listed(&left_out)
            ));
        }
        let message = message.map_or_else(|| default_message(&row), str::to_owned);
        let oid: Oid = self.writer.commit_files(&worktree, &files, &message)?;
        let commit = oid.as_str().to_owned();
        match record_commit(boards, id, &commit, None) {
            Ok(revision) => Ok(Committed {
                id: id.to_owned(),
                commit,
                files,
                left_out,
                refused,
                revision,
                taken_over: false,
            }),
            Err(e) => {
                self.pending().insert(
                    id.to_owned(),
                    Pending {
                        commit: commit.clone(),
                        files: files.clone(),
                        left_out,
                        refused,
                    },
                );
                Err(LifecycleError::Unrecorded {
                    id: id.to_owned(),
                    commit,
                    files,
                    cause: e.to_string(),
                })
            }
        }
    }
}

/// Puts `commit` on row `id` and clears its verdict (a verdict binds to the commit it was
/// given for).
fn record_commit(
    boards: &impl Boards,
    id: &str,
    commit: &str,
    new_base: Option<&str>,
) -> Result<u64> {
    boards.with_board(|s| {
        s.reload()?;
        let index = position(board_of(s)?, id)?;
        Ok(s.update(|b| {
            let rt = &mut b.rows[index].runtime;
            rt.commit = Some(commit.to_owned());
            if let Some(b) = new_base {
                rt.base = Some(b.to_owned());
            }
            rt.verdict = None;
            rt.review = None;
            rt.qc = None;
        })?)
    })
}

pub(crate) fn board_of(s: &BoardStore) -> Result<&Board> {
    s.board().ok_or(LifecycleError::Store(StoreError::NoBoard))
}

pub(crate) fn position(board: &Board, id: &str) -> Result<usize> {
    if !valid_id(id) {
        return refuse(format!("invalid id {id:?}"));
    }
    let mut at = board.rows.iter().enumerate().filter(|(_, r)| r.id == id);
    match (at.next(), at.next()) {
        (Some((i, _)), None) => Ok(i),
        (Some(_), Some(_)) => refuse(format!("{id} is on the board more than once")),
        _ => refuse(format!("no row {id} on the board")),
    }
}

/// The Files problem of a row, when its cell did not parse or names nothing.
pub(crate) fn files_problem(row: &Row) -> Option<String> {
    if let Some(p) = row.problems.iter().find(|p| p.starts_with("Files:")) {
        return Some(format!(
            "the Files cell of {} cannot be parsed ({p}); fix it first",
            row.id
        ));
    }
    row.files
        .is_empty()
        .then(|| format!("the Files cell of {} names no file", row.id))
}

/// The index of row `id` when it may get a worktree now.
fn startable(board: &Board, id: &str) -> Result<usize> {
    let index = position(board, id)?;
    let row = &board.rows[index];
    if let Some(p) = files_problem(row) {
        return refuse(p);
    }
    if !row.problems.is_empty() {
        return refuse(format!("{id} has problems: {}", row.problems.join("; ")));
    }
    if let Some(wt) = &row.runtime.worktree {
        return refuse(format!("{id} already has its worktree {wt}"));
    }
    match row.status_kind() {
        Some(
            Status::Queued
            | Status::Waiting
            | Status::Paused
            | Status::Blocked
            | Status::Stalled
            | Status::Fix,
        ) => Ok(index),
        _ => refuse(format!("{id} is {:?}, not a row to start", row.status)),
    }
}

/// Row `id` when its worktree may be committed.
fn committable<'a>(board: &'a Board, id: &str, worktree: &Path) -> Result<&'a Row> {
    let row = &board.rows[position(board, id)?];
    if let Some(p) = files_problem(row) {
        return refuse(p);
    }
    if matches!(
        row.status_kind(),
        Some(Status::Done | Status::Dropped | Status::Split | Status::Merging)
    ) {
        return refuse(format!("{id} is {:?}; nothing to commit", row.status));
    }
    let expected = worktree.to_string_lossy();
    match &row.runtime.worktree {
        None => refuse(format!("{id} has no worktree; call start_task first")),
        Some(wt) if *wt != expected => refuse(format!(
            "{id} records the worktree {wt}, not {expected}; nothing was committed"
        )),
        Some(_) => Ok(row),
    }
}

fn default_message(row: &Row) -> String {
    let task: String = row
        .task
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(72)
        .collect();
    let task = task.trim();
    if task.is_empty() {
        row.id.clone()
    } else {
        format!("{}: {task}", row.id)
    }
}

fn in_globs(globs: &[String], path: &str) -> bool {
    globs.iter().any(|g| glob_match(g, path))
}

/// Why git cannot be given `name` safely as a commit path, if so.
fn unsafe_name(name: &str) -> Option<&'static str> {
    if name.contains('\n') {
        Some("newline in the name")
    } else if name.contains('\0') {
        Some("NUL in the name")
    } else if name.starts_with('-') {
        Some("leading '-'")
    } else {
        None
    }
}

/// Splits changed paths into the ones a glob names, the rest (non-UTF-8 paths are never in
/// scope), and in-scope names that cannot be committed safely (with the reason).
fn scope(changed: &[PathBuf], globs: &[String]) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (mut files, mut left_out, mut refused) = (Vec::new(), Vec::new(), Vec::new());
    for p in changed {
        match p.to_str() {
            Some(s) if in_globs(globs, s) => match unsafe_name(s) {
                Some(why) => refused.push(format!("{s:?}: {why}")),
                None => files.push(s.to_owned()),
            },
            _ => left_out.push(p.to_string_lossy().into_owned()),
        }
    }
    (files, left_out, refused)
}

/// At most [`MAX_LISTED`] paths, then a count.
pub fn listed(paths: &[String]) -> String {
    if paths.is_empty() {
        return "none".to_owned();
    }
    let mut out = paths
        .iter()
        .take(MAX_LISTED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if paths.len() > MAX_LISTED {
        out.push_str(&format!(" and {} more", paths.len() - MAX_LISTED));
    }
    out
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// ---------------------------------------------------------------- glob matching

/// One element of a glob segment.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Lit(char),
    /// `?`: one character.
    One,
    /// `*`: any run of characters within the segment.
    Star,
    /// `[...]`: one character in (or, negated, not in) the ranges.
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

/// One `/` segment of a glob: `**` or a token list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seg {
    AnyDepth,
    Toks(Vec<Tok>),
}

impl Tok {
    fn matches(&self, c: char) -> bool {
        match self {
            Tok::Lit(l) => *l == c,
            Tok::One => true,
            Tok::Star => false,
            Tok::Class { negated, ranges } => {
                ranges.iter().any(|(a, b)| (*a..=*b).contains(&c)) != *negated
            }
        }
    }
}

/// Tokens of one segment; `None` for an unclosed `[`.
fn parse_segment(seg: &str) -> Option<Vec<Tok>> {
    let chars: Vec<char> = seg.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                if out.last() != Some(&Tok::Star) {
                    out.push(Tok::Star);
                }
                i += 1;
            }
            '?' => {
                out.push(Tok::One);
                i += 1;
            }
            '[' => {
                let mut j = i + 1;
                let negated = matches!(chars.get(j), Some('!' | '^'));
                if negated {
                    j += 1;
                }
                let start = j;
                // A `]` right after `[` or `[!` is a member, not the end.
                let mut end = None;
                let mut k = start;
                while k < chars.len() {
                    if chars[k] == ']' && k > start {
                        end = Some(k);
                        break;
                    }
                    k += 1;
                }
                let end = end?;
                let body = &chars[start..end];
                let mut ranges = Vec::new();
                let mut m = 0;
                while m < body.len() {
                    if m + 2 < body.len() && body[m + 1] == '-' {
                        ranges.push((body[m], body[m + 2]));
                        m += 3;
                    } else {
                        ranges.push((body[m], body[m]));
                        m += 1;
                    }
                }
                out.push(Tok::Class { negated, ranges });
                i = end + 1;
            }
            c => {
                out.push(Tok::Lit(c));
                i += 1;
            }
        }
    }
    Some(out)
}

/// Wildcard match with one backtrack point (the last star): O(pattern × text), no recursion.
/// `is_star` marks the elements that match any run, `step` matches one element to one item.
fn wild_match<P, T>(
    pat: &[P],
    text: &[T],
    is_star: impl Fn(&P) -> bool,
    step: impl Fn(&P, &T) -> bool,
) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut back: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pat.len() {
            if is_star(&pat[p]) {
                back = Some((p, t));
                p += 1;
                continue;
            }
            if step(&pat[p], &text[t]) {
                p += 1;
                t += 1;
                continue;
            }
        }
        match back {
            Some((bp, bt)) => {
                p = bp + 1;
                t = bt + 1;
                back = Some((bp, bt + 1));
            }
            None => return false,
        }
    }
    pat[p..].iter().all(is_star)
}

fn segment_match(toks: &[Tok], name: &str) -> bool {
    let chars: Vec<char> = name.chars().collect();
    wild_match(toks, &chars, |t| *t == Tok::Star, |t, c| t.matches(*c))
}

/// Whether the repo-relative `path` is named by the normalized glob `glob`: `*` and `?` within
/// one segment (by character), `[...]` classes, `**` for any number of segments, `{a,b}`
/// alternatives; a glob without wildcards also names everything below it (a directory). Strict
/// otherwise: an empty or unbalanced glob names nothing. Linear-time per alternative (no
/// backtracking recursion), so a hostile glob or name cannot stall a call.
pub fn glob_match(glob: &str, path: &str) -> bool {
    let glob = glob.trim().trim_start_matches("./").trim_end_matches('/');
    if glob.is_empty() || path.is_empty() {
        return false;
    }
    let Some(alternatives) = expand(glob) else {
        return false;
    };
    let names: Vec<&str> = path.split('/').collect();
    alternatives.iter().any(|g| {
        let Some(segs) = g
            .split('/')
            .map(|s| {
                if s == "**" {
                    Some(Seg::AnyDepth)
                } else {
                    parse_segment(s).map(Seg::Toks)
                }
            })
            .collect::<Option<Vec<Seg>>>()
        else {
            return false;
        };
        let full = wild_match(
            &segs,
            &names,
            |s| *s == Seg::AnyDepth,
            |s, name| matches!(s, Seg::Toks(t) if segment_match(t, name)),
        );
        let plain = !is_wild(g);
        full || (plain
            && names.len() > segs.len()
            && g.split('/').eq(names[..segs.len()].iter().copied()))
    })
}

fn is_wild(s: &str) -> bool {
    s.contains(['*', '?', '['])
}

/// `{a,b}` expansion (nesting allowed); `None` when unbalanced or over 64 alternatives.
fn expand(glob: &str) -> Option<Vec<String>> {
    let Some(open) = glob.find('{') else {
        return (!glob.contains('}')).then(|| vec![glob.to_owned()]);
    };
    let (mut depth, mut start, mut parts, mut close) = (0usize, open + 1, Vec::new(), None);
    for (i, c) in glob.char_indices().skip_while(|(i, _)| *i < open) {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    parts.push(&glob[start..i]);
                    close = Some(i);
                    break;
                }
            }
            ',' if depth == 1 => {
                parts.push(&glob[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    let close = close?;
    let mut out = Vec::new();
    for p in parts {
        out.extend(expand(&format!(
            "{}{p}{}",
            &glob[..open],
            &glob[close + 1..]
        ))?);
        if out.len() > 64 {
            return None;
        }
    }
    Some(out)
}

/// Temp git repos for the lifecycle tests here and in `tools.rs`: hermetic HOME, no system
/// config, never the real repo.
#[cfg(test)]
pub(crate) mod testkit {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;

    use vr_git_write::Options;

    use crate::orch::store::OrchestratorLock;

    pub const BOARD: &str = "# Board\n\n\
| ID | Task | Owner | Depends on | Tags | Rules | Files | Verify with | Size | Model | Status | Rounds |\n\
|---|---|---|---|---|---|---|---|---|---|---|---|\n\
| T1 | first task | be | — | | BASE | `src/a.rs`, `docs/*.md` | test | S | opus | queued | 0 |\n\
| T2 | bad files | be | — | | BASE | AI panel / terminal render path (found by repro) | test | S | opus | queued | 0 |\n\
| T3 | finished | be | — | | BASE | `src/c.rs` | test | S | opus | done | 0 |\n\
| -x | odd id | be | — | | BASE | `src/x.rs` | test | S | opus | queued | 0 |\n\
\nNotes.\n";

    pub struct Repo {
        pub dir: tempfile::TempDir,
        /// Canonical main worktree.
        pub root: PathBuf,
        pub home: PathBuf,
        pub lock: Arc<OrchestratorLock>,
    }

    impl Repo {
        /// A repo on `master` with `src/a.rs`, `b.txt` and the board `x` (not committed).
        pub fn new() -> Repo {
            let dir = tempfile::Builder::new()
                .prefix("vr-p2-8a-lifecycle-")
                .tempdir()
                .unwrap();
            let base = dir.path().canonicalize().unwrap();
            let root = base.join("repo");
            let home = base.join("home");
            std::fs::create_dir_all(&root).unwrap();
            std::fs::create_dir_all(&home).unwrap();
            let r = Repo {
                lock: Arc::new(placeholder_lock(&root)),
                dir,
                root,
                home,
            };
            r.git(&r.root, &["init", "-q", "-b", "master"]);
            r.git(&r.root, &["config", "user.name", "Repo Owner"]);
            r.git(&r.root, &["config", "user.email", "owner@example.invalid"]);
            r.write(&r.root, "src/a.rs", "a\n");
            r.write(&r.root, "b.txt", "b\n");
            r.git(&r.root, &["add", "src/a.rs", "b.txt"]);
            r.git(&r.root, &["commit", "-q", "-m", "init"]);
            r.write(&r.root, ".ai-dev-team/workspace/02_tasks-x.md", BOARD);
            r
        }

        pub fn opts(&self) -> Options {
            Options {
                env: Some(env(&self.home)),
                ..Options::default()
            }
        }

        pub fn git(&self, cwd: &Path, args: &[&str]) -> String {
            let out = Command::new("git")
                .current_dir(cwd)
                .env_clear()
                .envs(env(&self.home))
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
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        }

        pub fn write(&self, root: &Path, rel: &str, text: &str) {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }

    /// The lock needs `.ai-dev-team/` first; it is taken once the folder exists.
    fn placeholder_lock(root: &Path) -> OrchestratorLock {
        std::fs::create_dir_all(root.join(".ai-dev-team/workspace")).unwrap();
        OrchestratorLock::try_acquire(root).unwrap().unwrap()
    }

    fn env(home: &Path) -> Vec<(OsString, OsString)> {
        vec![
            ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
            ("HOME".into(), home.into()),
            ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::Repo;
    use super::*;
    use crate::orch::mcp::{Registry, ServerConfig};
    use crate::orch::store::Access;
    use std::sync::Mutex;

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
        boards.lock().unwrap().revision().unwrap()
    }

    fn refused<T: fmt::Debug>(r: Result<T>) -> String {
        match r {
            Err(LifecycleError::Refused(t)) => t,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn start_makes_the_worktree_and_records_it_then_commit_takes_only_the_row_files() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let rev0 = revision(&boards);
        let master = r.git(&r.root, &["rev-parse", "master"]);

        let started = git.start_task(&boards, "T1").unwrap();
        let wt = r.root.join(".claude/worktrees/T1");
        assert_eq!(started.worktree, wt);
        assert_eq!(started.branch, "team/T1");
        assert_eq!(started.base, master);
        assert_eq!(started.revision, rev0 + 1);
        assert_eq!(revision(&boards), rev0 + 1);
        assert_eq!(r.git(&wt, &["symbolic-ref", "HEAD"]), "refs/heads/team/T1");
        assert_eq!(r.git(&wt, &["rev-parse", "HEAD"]), master);
        let t1 = row(&boards, "T1");
        assert_eq!(t1.status, "in progress");
        assert_eq!(t1.runtime.worktree.as_deref(), Some(wt.to_str().unwrap()));
        assert_eq!(t1.runtime.branch.as_deref(), Some("team/T1"));
        assert!(t1.runtime.started_at.is_some());
        assert_eq!(
            started.worker_role(Agent::Developer),
            Role::Worker {
                task_id: "T1".into(),
                worktree: wt.clone(),
                agent: Agent::Developer,
            }
        );
        // The rendered markdown shows the new status too.
        let md =
            std::fs::read_to_string(r.root.join(".ai-dev-team/workspace/02_tasks-x.md")).unwrap();
        assert!(md.contains("| in progress |"), "{md}");

        // In scope: src/a.rs (modified), docs/new.md (untracked). Out: b.txt, extra.txt, src/z.rs.
        r.write(&wt, "src/a.rs", "a2\n");
        r.write(&wt, "docs/new.md", "doc\n");
        r.write(&wt, "b.txt", "b2\n");
        r.write(&wt, "extra.txt", "extra\n");
        r.write(&wt, "src/z.rs", "z\n");
        let done = git.commit_task(&boards, "T1", None).unwrap();
        assert_eq!(done.files, ["docs/new.md", "src/a.rs"]);
        assert_eq!(done.left_out, ["b.txt", "extra.txt", "src/z.rs"]);
        assert_eq!(done.commit, r.git(&wt, &["rev-parse", "HEAD"]));
        assert_eq!(done.revision, rev0 + 2);
        assert_eq!(
            r.git(&wt, &["show", "--name-only", "--format=", "HEAD"]),
            "docs/new.md\nsrc/a.rs"
        );
        assert_eq!(r.git(&wt, &["log", "-1", "--format=%s"]), "T1: first task");
        // The extra files stay uncommitted, nothing of them staged.
        assert_eq!(
            r.git(&wt, &["status", "--porcelain"]),
            "M b.txt\n?? extra.txt\n?? src/z.rs"
        );
        assert_eq!(
            row(&boards, "T1").runtime.commit.as_deref(),
            Some(done.commit.as_str())
        );
        // master never moved.
        assert_eq!(r.git(&r.root, &["rev-parse", "master"]), master);

        // Only out-of-scope changes left: refused, listed, nothing committed.
        let why = refused(git.commit_task(&boards, "T1", Some("again")));
        assert!(why.contains("b.txt") && why.contains("extra.txt"), "{why}");
        assert_eq!(r.git(&wt, &["rev-parse", "HEAD"]), done.commit);
        assert_eq!(revision(&boards), rev0 + 2);
    }

    #[test]
    fn start_refuses_rows_that_cannot_start_and_leaves_board_and_repo_alone() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let rev0 = revision(&boards);
        assert!(refused(git.start_task(&boards, "T2")).contains("Files"));
        assert!(refused(git.start_task(&boards, "T3")).contains("not a row to start"));
        assert!(refused(git.start_task(&boards, "NOPE")).contains("no row NOPE"));
        assert!(refused(git.start_task(&boards, "a/b")).contains("invalid id"));
        // vr-git-write's own worktree-name check surfaces (a leading '-' is never an option).
        match git.start_task(&boards, "-x") {
            Err(LifecycleError::Git(WriteError::Refused(t))) => {
                assert!(t.contains("worktree name"), "{t}")
            }
            other => panic!("expected a git refusal, got {other:?}"),
        }
        assert_eq!(revision(&boards), rev0);
        assert_eq!(row(&boards, "-x").status, "queued");
        assert!(row(&boards, "-x").runtime.is_empty());
        assert!(!r.root.join(".claude/worktrees").exists());
        assert_eq!(r.git(&r.root, &["branch", "--list", "team/*"]), "");

        // Started once: a second start is refused and makes nothing new.
        git.start_task(&boards, "T1").unwrap();
        assert!(refused(git.start_task(&boards, "T1")).contains("already has its worktree"));
        assert_eq!(revision(&boards), rev0 + 1);
        assert_eq!(r.git(&r.root, &["branch", "--list", "team/*"]), "+ team/T1");
    }

    #[test]
    fn start_takes_the_worktree_back_when_the_branch_exists_or_recording_fails() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        // The branch already exists: git refuses, no worktree, board unchanged.
        r.git(&r.root, &["branch", "team/T1"]);
        let rev0 = revision(&boards);
        assert!(matches!(
            git.start_task(&boards, "T1"),
            Err(LifecycleError::Git(WriteError::Failed { .. }))
        ));
        assert!(!r.root.join(".claude/worktrees/T1").exists());
        assert_eq!(revision(&boards), rev0);
        r.git(&r.root, &["branch", "-d", "team/T1"]);

        // A read-only board cannot record: the new worktree and branch are removed again.
        let ro = Mutex::new(BoardStore::open(&r.root, "x", Access::ReadOnly).unwrap());
        assert!(git.start_task(&ro, "T1").is_err());
        assert!(!r.root.join(".claude/worktrees/T1").exists());
        assert_eq!(r.git(&r.root, &["branch", "--list", "team/*"]), "");
        assert_eq!(revision(&boards), rev0);
    }

    #[test]
    fn commit_refuses_unstarted_rows_and_unparseable_files() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        assert!(refused(git.commit_task(&boards, "T1", None)).contains("start_task first"));
        // T2's Files cell does not parse: refused before any git call.
        assert!(refused(git.commit_task(&boards, "T2", None)).contains("cannot be parsed"));

        let started = git.start_task(&boards, "T1").unwrap();
        r.write(&started.worktree, "src/a.rs", "a2\n");
        let head = r.git(&started.worktree, &["rev-parse", "HEAD"]);
        // The Files cell turns unparseable after the start: no commit.
        {
            let mut s = boards.lock().unwrap();
            s.update(|b| {
                let row = b.rows.iter_mut().find(|x| x.id == "T1").unwrap();
                let bad = "terminal render path (found by repro)";
                row.files_cell = bad.into();
                row.files.clear();
                row.problems.push(format!("Files: {:?} is not a path", bad));
            })
            .unwrap();
        }
        let rev = revision(&boards);
        assert!(refused(git.commit_task(&boards, "T1", None)).contains("cannot be parsed"));
        assert_eq!(r.git(&started.worktree, &["rev-parse", "HEAD"]), head);
        assert_eq!(
            r.git(&started.worktree, &["status", "--porcelain"]),
            "M src/a.rs"
        );
        assert_eq!(revision(&boards), rev);

        // A worktree path on the board that is not the task's own: refused.
        {
            let mut s = boards.lock().unwrap();
            s.update(|b| {
                let row = b.rows.iter_mut().find(|x| x.id == "T1").unwrap();
                row.files = vec!["src/a.rs".into()];
                row.problems.clear();
                row.runtime.worktree = Some("/elsewhere".into());
            })
            .unwrap();
        }
        assert!(refused(git.commit_task(&boards, "T1", None)).contains("/elsewhere"));
        assert_eq!(r.git(&started.worktree, &["rev-parse", "HEAD"]), head);
    }

    #[test]
    fn worker_binding_follows_the_bind_root_contract() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let started = git.start_task(&boards, "T1").unwrap();
        let run = r.dir.path().join("run");
        let server = McpServer::start(ServerConfig::new(run, Registry::default())).unwrap();
        let token = server.issue(started.worker_role(Agent::Developer)).unwrap();
        bind_worker(&server, &token, std::process::id()).unwrap();
        let stranger = Token::generate().unwrap();
        assert!(refused(bind_worker(&server, &stranger, std::process::id())).contains("unknown"));
    }

    #[test]
    fn glob_match_table() {
        for (glob, path, want) in [
            ("src/a.rs", "src/a.rs", true),
            ("src/a.rs", "src/a.rsx", false),
            ("src/a.rs", "src/b.rs", false),
            ("./src/a.rs", "src/a.rs", true),
            ("docs/*.md", "docs/x.md", true),
            ("docs/*.md", "docs/sub/x.md", false),
            ("crates/x/tests/**", "crates/x/tests/a/b.rs", true),
            ("crates/x/tests/**", "crates/x/tests", true),
            ("crates/x/tests/**", "crates/x/src/a.rs", false),
            ("**/*.rs", "a/b/c.rs", true),
            ("a/**/c.rs", "a/c.rs", true),
            ("a/**/c.rs", "a/x/y/c.rs", true),
            ("src/{a,b}.rs", "src/b.rs", true),
            ("src/{a,b.rs", "src/b.rs", false),
            ("f?.rs", "f1.rs", true),
            ("f?.rs", "f12.rs", false),
            ("f[0-9].rs", "f7.rs", true),
            ("f[!0-9].rs", "f7.rs", false),
            ("f[!0-9].rs", "fa.rs", true),
            ("f[0-9.rs", "f7.rs", false),
            ("assets/team", "assets/team/x.md", true),
            ("assets/team/", "assets/team/x.md", true),
            ("assets/te*", "assets/team/x.md", false),
            ("", "a", false),
            ("a", "", false),
        ] {
            assert_eq!(glob_match(glob, path), want, "{glob} vs {path}");
        }
    }

    #[test]
    fn listed_caps_long_lists() {
        assert_eq!(listed(&[]), "none");
        let many: Vec<String> = (0..205).map(|i| format!("f{i}")).collect();
        let text = listed(&many);
        assert!(text.ends_with(" and 5 more"), "{text}");
        assert!(!text.contains("f200"));
    }
    fn wt_commit(r: &Repo, wt: &Path, files: &[(&str, &str)], msg: &str) -> String {
        for (f, text) in files {
            r.write(wt, f, text);
            r.git(wt, &["add", "--", f]);
        }
        r.git(wt, &["commit", "-q", "-m", msg]);
        r.git(wt, &["rev-parse", "HEAD"])
    }

    #[test]
    fn a_commit_made_outside_commit_task_or_a_switched_branch_is_refused() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let s = git.start_task(&boards, "T1").unwrap();
        assert_eq!(
            row(&boards, "T1").runtime.base.as_deref(),
            Some(s.base.as_str())
        );
        // A worker commits by itself, sneaking an out-of-scope file onto the branch.
        let sneaked = wt_commit(
            &r,
            &s.worktree,
            &[("src/a.rs", "a2\n"), ("extra.txt", "x\n")],
            "sneak",
        );
        r.write(&s.worktree, "docs/n.md", "n\n");
        let why = refused(git.commit_task(&boards, "T1", None));
        assert!(why.contains("not made by commit_task"), "{why}");
        assert_eq!(r.git(&s.worktree, &["rev-parse", "HEAD"]), sneaked);
        // The merge-side check sees the foreign file too.
        let why = refused(git.branch_scope_ok(&row(&boards, "T1")));
        assert!(
            why.contains("extra.txt") && !why.contains("src/a.rs"),
            "{why}"
        );
        assert!(row(&boards, "T1").runtime.commit.is_none());

        // A worktree switched to another team branch is refused as well.
        let r2 = Repo::new();
        let (git2, boards2) = open(&r2);
        let s2 = git2.start_task(&boards2, "T1").unwrap();
        r2.git(&s2.worktree, &["switch", "-q", "-c", "team/other"]);
        r2.write(&s2.worktree, "src/a.rs", "a2\n");
        let why = refused(git2.commit_task(&boards2, "T1", None));
        assert!(why.contains("refs/heads/team/other"), "{why}");
        assert_eq!(
            r2.git(&s2.worktree, &["rev-parse", "HEAD"]),
            r2.git(&r2.root, &["rev-parse", "master"])
        );
    }

    #[test]
    fn a_lost_commit_record_is_taken_over_after_a_restart() {
        // Review P2-8a #12: the commit exists, the board never recorded it, and the memory of
        // it died with the process.
        let r = Repo::new();
        let (git, boards) = open(&r);
        let s = git.start_task(&boards, "T1").unwrap();
        let lost = wt_commit(&r, &s.worktree, &[("src/a.rs", "a2\n")], "lost");
        let (git2, _) = open(&r);
        let c = git2.commit_task(&boards, "T1", None).unwrap();
        assert_eq!(c.commit, lost);
        assert_eq!(c.files, ["src/a.rs"]);
        assert_eq!(
            row(&boards, "T1").runtime.commit.as_deref(),
            Some(lost.as_str())
        );
        // Work after it commits on top as usual.
        r.write(&s.worktree, "docs/n.md", "n\n");
        let c2 = git2.commit_task(&boards, "T1", None).unwrap();
        assert_eq!(c2.files, ["docs/n.md"]);
        // Two commits on top of the recorded one are not taken over.
        wt_commit(&r, &s.worktree, &[("src/a.rs", "a3\n")], "x1");
        wt_commit(&r, &s.worktree, &[("src/a.rs", "a4\n")], "x2");
        let why = refused(git2.commit_task(&boards, "T1", None));
        assert!(why.contains("not made by commit_task"), "{why}");
    }

    #[test]
    fn branch_scope_ok_passes_scoped_work_and_names_the_tip() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let s = git.start_task(&boards, "T1").unwrap();
        assert_eq!(git.branch_scope_ok(&row(&boards, "T1")).unwrap(), s.base);
        r.write(&s.worktree, "src/a.rs", "a2\n");
        let c = git.commit_task(&boards, "T1", None).unwrap();
        assert_eq!(git.branch_scope_ok(&row(&boards, "T1")).unwrap(), c.commit);
        // No base recorded (a row started before bases were kept): refused.
        boards
            .lock()
            .unwrap()
            .update(|b| b.rows[0].runtime.base = None)
            .unwrap();
        assert!(refused(git.branch_scope_ok(&row(&boards, "T1"))).contains("no recorded base"));
        assert!(refused(git.commit_task(&boards, "T1", None)).contains("no recorded base"));
    }

    #[test]
    fn a_markdown_edited_during_the_commit_is_re_imported_and_the_commit_recorded() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let s = git.start_task(&boards, "T1").unwrap();
        // A post-commit hook edits the markdown while the commit runs: the record re-imports
        // the diverged board first, then records.
        let md = r.root.join(".ai-dev-team/workspace/02_tasks-x.md");
        let hook = r.root.join(".git/hooks/post-commit");
        std::fs::write(
            &hook,
            format!("#!/bin/sh\nprintf '\\n' >> '{}'\n", md.display()),
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        r.write(&s.worktree, "src/a.rs", "a2\n");
        let c = git.commit_task(&boards, "T1", None).unwrap();
        assert_eq!(
            row(&boards, "T1").runtime.commit.as_deref(),
            Some(c.commit.as_str())
        );
    }

    /// Fails the n-th board access once (1-based), with a store refusal.
    struct Flaky {
        inner: Mutex<BoardStore>,
        calls: std::cell::Cell<usize>,
        fail_at: usize,
    }

    impl Boards for Flaky {
        fn with_board<T>(&self, f: impl FnOnce(&mut BoardStore) -> Result<T>) -> Result<T> {
            let n = self.calls.get() + 1;
            self.calls.set(n);
            if n == self.fail_at {
                return Err(LifecycleError::Store(StoreError::ReadOnly));
            }
            self.inner.with_board(f)
        }
    }

    #[test]
    fn a_commit_the_board_did_not_take_is_named_and_recorded_on_the_next_call() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let s = git.start_task(&boards, "T1").unwrap();
        boards
            .lock()
            .unwrap()
            .update(|b| b.rows[0].runtime.verdict = Some("APPROVED".into()))
            .unwrap();
        // Access 1 reads the row, access 2 records the commit: that one fails.
        let flaky = Flaky {
            inner: boards,
            calls: std::cell::Cell::new(0),
            fail_at: 2,
        };
        r.write(&s.worktree, "src/a.rs", "a2\n");
        let head = match git.commit_task(&flaky, "T1", None) {
            Err(e @ LifecycleError::Unrecorded { .. }) => {
                let LifecycleError::Unrecorded { commit, files, .. } = &e else {
                    unreachable!()
                };
                assert_eq!(files, &["src/a.rs"]);
                assert!(e.to_string().contains(commit.as_str()), "{e}");
                commit.clone()
            }
            other => panic!("expected an unrecorded commit, got {other:?}"),
        };
        assert_eq!(r.git(&s.worktree, &["rev-parse", "HEAD"]), head);
        assert!(row(&flaky.inner, "T1").runtime.commit.is_none());
        // The next call records it (nothing new in scope) and clears the old verdict.
        let c = git.commit_task(&flaky, "T1", None).unwrap();
        assert_eq!(c.commit, head);
        assert_eq!(c.files, ["src/a.rs"]);
        let t1 = row(&flaky.inner, "T1");
        assert_eq!(t1.runtime.commit.as_deref(), Some(head.as_str()));
        assert!(t1.runtime.verdict.is_none());
        // And later work commits on top of it normally.
        r.write(&s.worktree, "docs/x.md", "x\n");
        let c2 = git.commit_task(&flaky, "T1", None).unwrap();
        assert_eq!(c2.files, ["docs/x.md"]);
    }

    #[test]
    fn a_new_commit_clears_the_verdict() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let s = git.start_task(&boards, "T1").unwrap();
        boards
            .lock()
            .unwrap()
            .update(|b| b.rows[0].runtime.verdict = Some("APPROVED".into()))
            .unwrap();
        r.write(&s.worktree, "src/a.rs", "a2\n");
        git.commit_task(&boards, "T1", None).unwrap();
        assert!(row(&boards, "T1").runtime.verdict.is_none());
    }

    #[test]
    fn an_in_scope_name_with_a_newline_is_refused_and_the_rest_commits() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        let s = git.start_task(&boards, "T1").unwrap();
        r.write(&s.worktree, "docs/a\nb.md", "x\n");
        r.write(&s.worktree, "src/a.rs", "a2\n");
        let c = git.commit_task(&boards, "T1", None).unwrap();
        assert_eq!(c.files, ["src/a.rs"]);
        assert_eq!(c.refused.len(), 1);
        assert!(c.refused[0].contains("newline"), "{:?}", c.refused);
        // Only refused names in scope: a clear refusal.
        let why = refused(git.commit_task(&boards, "T1", None));
        assert!(
            why.contains("in scope but refused") && why.contains("newline"),
            "{why}"
        );

        let globs = vec!["x/*".to_owned()];
        let changed: Vec<PathBuf> = ["x/ok", "x/a\nb", "x/-o", "y/z"]
            .iter()
            .map(PathBuf::from)
            .collect();
        let (files, left, bad) = scope(&changed, &globs);
        assert_eq!(files, ["x/ok", "x/-o"]);
        assert_eq!(left, ["y/z"]);
        assert_eq!(bad.len(), 1);
        let (_, _, bad) = scope(&[PathBuf::from("-x")], &["*".to_owned()]);
        assert!(bad[0].contains("leading"));
    }

    #[test]
    fn an_interrupted_start_is_adopted_when_clean_and_named_when_not() {
        let r = Repo::new();
        let (git, boards) = open(&r);
        // vr-ide died after worktree_add: worktree and branch exist, row still queued.
        let w = GitWriter::open(&r.root, r.opts()).unwrap();
        let base = Oid::new(&r.git(&r.root, &["rev-parse", "master"])).unwrap();
        let wt = r.root.join(".claude/worktrees/T1");
        w.worktree_add(&wt, &Branch::new("team/T1").unwrap(), &base)
            .unwrap();
        let s = git.start_task(&boards, "T1").unwrap();
        assert!(s.adopted);
        assert_eq!(
            row(&boards, "T1").runtime.base.as_deref(),
            Some(base.as_str())
        );

        // A leftover with changes is not taken over; the message names it.
        let r2 = Repo::new();
        let (git2, boards2) = open(&r2);
        let w2 = GitWriter::open(&r2.root, r2.opts()).unwrap();
        let wt2 = r2.root.join(".claude/worktrees/T1");
        w2.worktree_add(&wt2, &Branch::new("team/T1").unwrap(), &base_of(&r2))
            .unwrap();
        r2.write(&wt2, "src/a.rs", "half done\n");
        let why = refused(git2.start_task(&boards2, "T1"));
        assert!(
            why.contains("leftover worktree") && why.contains("team/T1"),
            "{why}"
        );
        assert!(row(&boards2, "T1").runtime.is_empty());
        assert!(wt2.join("src/a.rs").exists());
    }

    fn base_of(r: &Repo) -> Oid {
        Oid::new(&r.git(&r.root, &["rev-parse", "master"])).unwrap()
    }

    #[test]
    fn hostile_globs_and_names_finish_fast_and_match_by_character() {
        let t0 = std::time::Instant::now();
        let name = "a".repeat(255);
        assert!(!glob_match(&format!("{}b", "*a".repeat(30)), &name));
        let deep = vec!["d"; 200].join("/") + "/y";
        assert!(!glob_match(&format!("{}x", "**/".repeat(30)), &deep));
        assert!(glob_match(&format!("{}y", "**/".repeat(30)), &deep));
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(1),
            "{:?}",
            t0.elapsed()
        );
        assert!(glob_match("?.md", "é.md"));
        assert!(!glob_match("??.md", "é.md"));
        assert!(!glob_match("[!a].md", "a.md"));
        assert!(glob_match("[!a].md", "é.md"));
        assert!(glob_match("[]x].md", "].md"));
    }
}
