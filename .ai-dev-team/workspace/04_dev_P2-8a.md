# P2-8a Task git lifecycle — developer notes

Worktree: .claude/worktrees/p2-8a (branch team/p2-8a, from master 895839f).

## Progress
- step 0: read task row, plan "Git writes", threat model SEC-O1/O3, notes P2-4 (vr-git-write API), P2-7 (tools registry), P2-0 (runtime), mcp.rs bind_root contract.
- step 1: gap found: vr-git-write has no read of the main commit or of the worktree's changed files, and vr-git's read allow-list has no `status`; added two read-only methods to vr-git-write (disclosed below) + test.
- step 2: lifecycle.rs filled (TaskGit start/commit, glob matcher, bind_worker, testkit) + tests; tools.rs registers start_task/commit_task; Cargo.toml dep.
- step 3: tests running via run-heavy.
- step 4: tests green (31), guard green, target-p28a deleted; nothing staged; nothing running.

## Changes
- crates/vr-ide/src/orch/lifecycle.rs: `TaskGit::{open, worktree_of, start_task, commit_task}`, `Boards` trait (store access for one call; impl for `Mutex<BoardStore>`), `Started` (+ `worker_role()`), `Committed`, `LifecycleError`, `bind_worker(server, token, pid)`, `glob_match`, `listed`, `MAIN_BRANCH`; `#[cfg(test)] pub(crate) mod testkit` (hermetic temp git repo + board, shared with tools.rs tests); 7 tests.
  - start_task: row must exist once, have no problems (unparseable Files → refused), name files, have no recorded worktree, and be queued/waiting/paused/blocked/fix. Base = `refs/heads/master` via vr-git-write; `worktree_add(<repo>/.claude/worktrees/<id>, team/<id>, base)`; then re-checks the row under the store lock and records status `in progress`, runtime worktree (absolute), branch, started_at (commit/verdict cleared). A failed record removes the worktree and deletes the branch again (`branch -d`).
  - commit_task: row must exist, Files parsed and non-empty, not done/dropped/split/merging, runtime worktree == the task's own path. `changed_files` ∩ `glob_match(row.files)` committed by name via `commit_files`; the rest returned as left_out (non-UTF-8 paths are never in scope); empty scope → refused with the list. Message: arg or `<id>: <task first line, 72 chars>`. Records runtime.commit.
  - Git runs outside the store lock; the row is checked again before recording.
- crates/vr-ide/src/orch/tools.rs: `Kind::StartTask`, `Kind::CommitTask` (leader only; schema id/board, commit `message` ≤ 2000); `ToolConfig.main_branch` (default master) and `ToolConfig.git` (vr-git-write Options, timeout capped at 40 s < CALL_LIMIT); `ToolEnv.task_git` opened lazily; `EnvBoards` adapter over `with_store`; `Failure::lifecycle`. Tool lists in the socket test updated; worker refused both tools; new test through the tool layer.
- crates/vr-ide/Cargo.toml: `vr-git-write.workspace = true`; Cargo.lock: vr-ide dependency line only.
- OUT OF LIST (disclosed, needed): crates/vr-git-write/src/lib.rs gains two READ-ONLY methods, `branch_oid(&MainBranch) -> Oid` (`rev-parse --verify --quiet --end-of-options refs/heads/<main>^{commit}`) and `changed_files(worktree) -> Vec<PathBuf>` (task worktree check via worktree_path + linked_worktree(Task), then `status --porcelain=v1 -z --untracked-files=all --no-renames --ignore-submodules=all`, own hardened runner, so fsmonitor stays off). Neither existed and vr-git's read allow-list has no `status`/main-branch rev-parse; running git from lifecycle.rs would have duplicated the hardening and hit place_audit. Test `reads_for_the_task_lifecycle_name_the_main_commit_and_the_changed_files` in crates/vr-git-write/tests/write.rs. No write verb changed.

## Rider (review_P2-6 bind_root)
No worker spawn exists yet (P2-12a). This row exposes what the spawner binds: `Started::worker_role()` (Role::Worker{task_id, worktree}) to issue the token for, and `lifecycle::bind_worker(&server, &token, pid)` to call right after spawn returns (doc restates the mcp.rs contract; refusal → stop process, revoke token). Test `worker_binding_follows_the_bind_root_contract` (real server, own pid binds; unknown token refused).

## Evidence
- `run-heavy.sh cargo test -p vr-ide --lib -- orch::lifecycle orch::tools place_audit` → `test result: ok. 31 passed; 0 failed` (7 lifecycle, 13 tools incl. new start_and_commit_task_tools_scope_the_commit_and_stay_leader_only, 11 place_audit).
  - state counts: start → revision +1, status in progress, runtime worktree/branch/started_at, markdown re-rendered; commit → revision +2, runtime.commit = HEAD; refusals leave the revision unchanged.
  - extra changed files (b.txt modified, extra.txt and src/z.rs untracked) stay uncommitted: `git status --porcelain` after commit = `M b.txt / ?? extra.txt / ?? src/z.rs`; commit holds exactly docs/new.md + src/a.rs; master unchanged.
  - unparseable Files refused for start (T2) and for commit (before any git call; HEAD unchanged); unstarted row and foreign recorded worktree refused.
  - vr-git-write validation surfaces: id `-x` → `Git(Refused("worktree name ..."))`, board and repo untouched; existing branch → `Git(Failed)` no worktree; read-only store → worktree and branch rolled back.
- `run-heavy.sh cargo test -p vr-git-write` → 9 + 34 passed.
- Guard via run-heavy → `Finished dev profile ... in 2m 29s`, exit=0.
- Temp repos: tempfile dirs `vr-p2-8a-lifecycle-*` (auto-removed, 0 left). No git write on the real repo (no team/T1 there). target-p28a deleted.

## Reuse
| Need | Found | Used |
|---|---|---|
| git writes | vr-git-write GitWriter | yes (+2 read methods) |
| glob alphabet / brace rules | sched::glob_overlap (overlap only, private expand) | own strict matcher in lifecycle.rs (overlap ≠ match); globset is only a transitive dep, no new package |
| store access | ToolEnv::with_store | via EnvBoards adapter |

## Rule compliance
| Rule | Status | Note |
|---|---|---|
| BASE scope | pass (disclosed) | listed files + vr-git-write read methods/test (see above) |
| BASE-10 related tests | pass | orch::lifecycle orch::tools place_audit, vr-git-write |
| BASE-14/15 | pass | background tasks by notification; no pkill; own pids only |
| BASE-17 | pass | no new package (workspace dep only) |
| BASE-19 notes | pass | this file |
| BASE-25 guard | pass | via run-heavy, exit 0 |
| COST / USER-8 | pass | heavy runs via run-heavy; target-p28a deleted; nothing running |
| AC-O4 | pass | worktree + team/<id> branch from master, recorded on the board |
| SEC-O1 | pass | all writes via vr-git-write typed verbs; reads via its hardened runner; no git argv in vr-ide |
| SEC-O3 | pass | changed ∩ globs committed by name, rest reported never added, unparseable Files refused |

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings

## Round 1 (review_P2-8a.md: F1-F2 major, F3-F7 minor, F8-F10 nit)
| Finding | Fix | Test |
|---|---|---|
| F1 branch scope | start records `runtime.base` (new optional Runtime field, board.rs, serde default/skip so old JSON loads; store keeps runtime on re-import). commit_task requires runtime.branch == team/<id>, worktree HEAD ref == refs/heads/team/<id>, tip == runtime.commit or base, else refused before any write; then `branch_scope_ok`. New pub `TaskGit::branch_scope_ok(&Row) -> tip`: every file of `diff base..tip` must be in the globs (base must be an ancestor). P2-8b calls it before merging. | `a_commit_made_outside_commit_task_or_a_switched_branch_is_refused` (sneaked worker commit incl. extra.txt: refused, branch_scope_ok names extra.txt only; switched to team/other: refused), `branch_scope_ok_passes_scoped_work_and_names_the_tip` (also no base → refused) |
| F2 unrecorded commit | record failure after a commit returns `LifecycleError::Unrecorded{id, commit, files, cause}` (text names the oid + files); kept in `TaskGit.pending`; the next commit_task records it once HEAD is still that oid (returns it when nothing new is in scope). Note: a diverged markdown is not a failure: the record reloads (re-import) first. | `a_commit_the_board_did_not_take_is_named_and_recorded_on_the_next_call` (record step fails once via a test Boards wrapper), `a_markdown_edited_during_the_commit_is_re_imported_and_the_commit_recorded` (post-commit hook edits the markdown) |
| F3 verdict | the commit record clears runtime.verdict (a verdict binds to its commit) | `a_new_commit_clears_the_verdict`, F2 test |
| F4 undo only before a write | undo only for Refused / Board / Store{Stale, Diverged, ReadOnly, NoBoard, BadFeature}; other errors keep worktree + branch and say so (start adopts them later) | read-only case in `start_takes_the_worktree_back_...` |
| F5 unsafe names | in-scope names with newline, NUL or leading '-' go to `Committed.refused` with the reason; the rest commits; only refused names → clear refusal | `an_in_scope_name_with_a_newline_is_refused_and_the_rest_commits` (+ scope table) |
| F6 linear glob | tokenized matcher, one-backtrack-point wildcard algorithm per segment and for `**` over segments (O(pattern × text), no recursion) | `hostile_globs_and_names_finish_fast_and_match_by_character` (<1 s) |
| F7 interrupted start | worktree_add "already exists" → adopt when on team/<id>, at the current main commit, clean; else refuse naming leftover worktree + branch | `an_interrupted_start_is_adopted_when_clean_and_named_when_not` |
| F8 | `--no-optional-locks` before `status` in changed_files | existing vr-git-write test |
| F9 | `?` and classes match chars | glob test (é) |
| F10 | bind_worker doc: once per token; revokes the token itself on refusal | `worker_binding_follows_the_bind_root_contract` |
Also vr-git-write (off-row, read-only, disclosed like round 0): `task_head(worktree) -> (ref, Oid)` and `changed_between(&Oid, &Branch) -> (tip, files)` (`merge-base --is-ancestor`, `diff --name-only -z --no-renames --no-ext-diff --no-textconv`); test `task_head_and_changed_between_read_the_branch`. tools.rs: start result has `adopted`, commit result has `refused`.
Files this round: crates/vr-ide/src/orch/{lifecycle.rs, tools.rs, board.rs}, crates/vr-git-write/src/lib.rs, crates/vr-git-write/tests/write.rs.

### Round 1 evidence
- `run-heavy.sh cargo test -p vr-ide --lib -- orch::lifecycle orch::tools place_audit` → `test result: ok. 39 passed; 0 failed`.
- `run-heavy.sh cargo test -p vr-git-write` → 9 + 35 passed.
- Guard via run-heavy → `Finished dev profile ... in 1m 55s`, exit=0. target-p28a deleted; nothing staged; nothing running; no git write on the real repo.

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
