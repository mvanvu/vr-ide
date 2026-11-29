//! Task git lifecycle (plan "Git writes", SEC-O1, SEC-O3): a task gets its own worktree on its
//! own branch, and its commit holds only the files its row names.
//!
//! - start: `<repo>/.claude/worktrees/<id>` on a new branch `team/<id>` from the main branch
//!   (`master`), made through `vr-git-write` (the only git write path); the row then becomes
//!   `in progress` with its worktree, branch and start time recorded through the board store.
//!   A recording that fails takes the new worktree and branch back.
//! - commit: the files changed in that worktree AND matched by the row's normalized `files`
//!   globs are committed by name; every other changed file is reported and never added. A row
//!   whose Files cell did not parse, or names no file, cannot commit.
//! - The worker that runs in the worktree is bound to it: [`Started::worker_role`] is the role
//!   its session token is issued for, and [`bind_worker`] is the spawner's half of the mcp
//!   `bind_root` contract (P2-12a calls it right after the spawn returns).
//!
//! Git work runs outside the store's lock; the row is checked again before the result is
//! recorded, so a row that changed meanwhile is refused rather than overwritten.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use vr_git_write::{Branch, GitWriter, MainBranch, Oid, Options, WriteError};

use super::board::{Board, Row, Status, valid_id};
use super::mcp::{McpServer, Role, Token};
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
}

impl fmt::Display for LifecycleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LifecycleError::Refused(t) => write!(f, "refused: {t}"),
            LifecycleError::Git(e) => write!(f, "git: {e}"),
            LifecycleError::Store(e) => write!(f, "board: {e}"),
            LifecycleError::Board { text, .. } => f.write_str(text),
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

/// Access to one board's store for the length of a call (the tools keep stores behind a lock).
pub trait Boards {
    fn with_board<T>(&self, f: impl FnOnce(&mut BoardStore) -> Result<T>) -> Result<T>;
}

impl Boards for std::sync::Mutex<BoardStore> {
    fn with_board<T>(&self, f: impl FnOnce(&mut BoardStore) -> Result<T>) -> Result<T> {
        let mut s = self
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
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
}

impl Started {
    /// The role the worker's session token is issued for: bound to this task and worktree.
    pub fn worker_role(&self) -> Role {
        Role::Worker {
            task_id: self.id.clone(),
            worktree: self.worktree.clone(),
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
    pub revision: u64,
}

/// The spawner's half of the mcp `bind_root` contract: bind `token` (issued for
/// [`Started::worker_role`]) to the worker process `pid` right after its spawn returns, before
/// anything else is done for that process. A refusal means the process or token is unknown;
/// the spawner then stops the process and revokes the token.
pub fn bind_worker(server: &McpServer, token: &Token, pid: u32) -> Result<()> {
    if server.bind_root(token, pid) {
        Ok(())
    } else {
        refuse(format!(
            "worker process {pid} or its token is unknown; stop it and revoke the token"
        ))
    }
}

/// Git writes of task worktrees on one repo.
#[derive(Debug, Clone)]
pub struct TaskGit {
    writer: GitWriter,
    main: MainBranch,
}

impl TaskGit {
    /// Opens the repo whose main worktree is `repo` (absolute); `main` is the branch tasks
    /// start from.
    pub fn open(repo: &Path, main: &str, opts: Options) -> Result<TaskGit> {
        Ok(TaskGit {
            writer: GitWriter::open(repo, opts)?,
            main: MainBranch::new(main)?,
        })
    }

    /// Where task `id` has its worktree.
    pub fn worktree_of(&self, id: &str) -> PathBuf {
        self.writer.worktrees_dir().join(id)
    }

    fn branch_of(id: &str) -> Result<Branch> {
        Ok(Branch::new(&format!("{}{id}", Branch::PREFIX))?)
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
        self.writer.worktree_add(&worktree, &branch, &base)?;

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
            }),
            Err(e) => {
                // Not recorded: take the fresh worktree and branch back.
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

    /// Commits the files changed in row `id`'s worktree that its `files` globs name; the other
    /// changed files are reported and stay uncommitted. `message` defaults to `<id>: <task>`.
    pub fn commit_task(
        &self,
        boards: &impl Boards,
        id: &str,
        message: Option<&str>,
    ) -> Result<Committed> {
        let (globs, default_message) = boards.with_board(|s| {
            s.reload()?;
            let row = committable(board_of(s)?, id, &self.worktree_of(id))?;
            Ok((row.files.clone(), default_message(row)))
        })?;
        let worktree = self.worktree_of(id);
        let changed = self.writer.changed_files(&worktree)?;
        let (files, left_out) = scope(&changed, &globs);
        if files.is_empty() {
            return refuse(format!(
                "no changed file of {id} is in its Files globs; changed outside them: {}",
                listed(&left_out)
            ));
        }
        let message = message.map_or(default_message, str::to_owned);
        let oid: Oid = self.writer.commit_files(&worktree, &files, &message)?;
        let commit = oid.as_str().to_owned();
        let revision = boards.with_board(|s| {
            s.reload()?;
            let index = position(board_of(s)?, id)?;
            Ok(s.update(|b| b.rows[index].runtime.commit = Some(commit.clone()))?)
        })?;
        Ok(Committed {
            id: id.to_owned(),
            commit,
            files,
            left_out,
            revision,
        })
    }
}

fn board_of(s: &BoardStore) -> Result<&Board> {
    s.board().ok_or(LifecycleError::Store(StoreError::NoBoard))
}

fn position(board: &Board, id: &str) -> Result<usize> {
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
fn files_problem(row: &Row) -> Option<String> {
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
        Some(Status::Queued | Status::Waiting | Status::Paused | Status::Blocked | Status::Fix) => {
        }
        _ => return refuse(format!("{id} is {:?}, not a row to start", row.status)),
    }
    Ok(index)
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

/// Splits changed paths into the ones a glob names and the rest (non-UTF-8 paths are never in
/// scope).
fn scope(changed: &[PathBuf], globs: &[String]) -> (Vec<String>, Vec<String>) {
    let mut files = Vec::new();
    let mut left_out = Vec::new();
    for p in changed {
        match p.to_str() {
            Some(s) if globs.iter().any(|g| glob_match(g, s)) => files.push(s.to_owned()),
            _ => left_out.push(p.to_string_lossy().into_owned()),
        }
    }
    (files, left_out)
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

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Whether the repo-relative `path` is named by the normalized glob `glob`: `*` and `?` within
/// one segment, `[...]` classes, `**` for any number of segments, `{a,b}` alternatives; a glob
/// without wildcards also names everything below it (a directory). Strict otherwise: an empty
/// or unbalanced glob names nothing.
pub fn glob_match(glob: &str, path: &str) -> bool {
    let glob = glob.trim().trim_start_matches("./").trim_end_matches('/');
    if glob.is_empty() || path.is_empty() {
        return false;
    }
    let Some(alternatives) = expand(glob) else {
        return false;
    };
    let segs: Vec<&str> = path.split('/').collect();
    alternatives.iter().any(|g| {
        let pat: Vec<&str> = g.split('/').collect();
        segments_match(&pat, &segs)
            || (!is_wild(g) && segs.len() > pat.len() && segs.starts_with(&pat))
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

fn segments_match(pat: &[&str], segs: &[&str]) -> bool {
    match pat.split_first() {
        None => segs.is_empty(),
        Some((&"**", rest)) => (0..=segs.len()).any(|i| segments_match(rest, &segs[i..])),
        Some((p, rest)) => segs.split_first().is_some_and(|(s, tail)| {
            segment_match(p.as_bytes(), s.as_bytes()) && segments_match(rest, tail)
        }),
    }
}

/// One segment: `*`, `?` and `[...]` (`!` or `^` negates, `a-z` ranges).
fn segment_match(pat: &[u8], text: &[u8]) -> bool {
    match pat.split_first() {
        None => text.is_empty(),
        Some((b'*', rest)) => (0..=text.len()).any(|i| segment_match(rest, &text[i..])),
        Some((b'?', rest)) => !text.is_empty() && segment_match(rest, &text[1..]),
        Some((b'[', rest)) => {
            let Some((&c, tail)) = text.split_first() else {
                return false;
            };
            let (negated, body) = match rest.first() {
                Some(b'!' | b'^') => (true, &rest[1..]),
                _ => (false, rest),
            };
            // A `]` right after `[` or `[!` is a member, not the end.
            let Some(end) = body.iter().skip(1).position(|&b| b == b']').map(|e| e + 1) else {
                return false;
            };
            let class = &body[..end];
            let mut hit = false;
            let mut i = 0;
            while i < class.len() {
                if i + 2 < class.len() && class[i + 1] == b'-' {
                    hit |= (class[i]..=class[i + 2]).contains(&c);
                    i += 3;
                } else {
                    hit |= class[i] == c;
                    i += 1;
                }
            }
            hit != negated && segment_match(&body[end + 1..], tail)
        }
        Some((c, rest)) => text.first() == Some(c) && segment_match(rest, &text[1..]),
    }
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
            r.write(&r.root, ".vr-team/workspace/02_tasks-x.md", BOARD);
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

    /// The lock needs `.vr-team/` first; it is taken once the folder exists.
    fn placeholder_lock(root: &Path) -> OrchestratorLock {
        std::fs::create_dir_all(root.join(".vr-team/workspace")).unwrap();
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
            started.worker_role(),
            Role::Worker {
                task_id: "T1".into(),
                worktree: wt.clone()
            }
        );
        // The rendered markdown shows the new status too.
        let md = std::fs::read_to_string(r.root.join(".vr-team/workspace/02_tasks-x.md")).unwrap();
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
        let token = server.issue(started.worker_role()).unwrap();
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
}
