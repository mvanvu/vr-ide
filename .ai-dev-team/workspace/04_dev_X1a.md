# X1a Git status per file API
Worktree: /home/vu-dev/DEV/vr-ide/.worktrees/x1a (branch team/x1a, base 41e7ab9). Not committed.

- Files changed:
  - `crates/vr-git/src/status.rs` (new): `Repo::status`, `Status`, `StatusEntry`, `FileStatus`, porcelain v2 parser, roll-up.
  - `crates/vr-git/src/lib.rs`: `mod status;` + re-exports.
  - `crates/vr-git/src/read_commands.rs`: `status` on the allow-list (5 words; `--porcelain=v2`, `-z`, `--ignore-submodules=dirty` required) + unit test.
  - `crates/vr-git/src/worker.rs`: `Request::Status` / `Reply::Status` (repo-wide kind 2; later kinds renumbered 3..5, `REPO_WIDE_KINDS = 3`).
  - `crates/vr-git/tests/status.rs` (new), `crates/vr-git/tests/security.rs` (status in the hostile-config sweep + submodule filter test), `crates/vr-git/tests/exec.rs` (status in the seam-vs-local sweep, which also proves the allow-list table is exactly what vr-git issues).
  - `crates/vr-remote/tests/git.rs`: status over the testkit server, incl. the server's output cap.
  - No vr-proto / vr-server source change: the remote path is `GitRun` through `Remote::git_exec()` (the same one `line_changes`/blame use); vr-server re-checks `vr_git::check_args`, so the new allow-list entry is all it needs. No vr-ide / vr-window change (vr-ide compiles unchanged: `cargo check -p vr-ide --all-targets` clean).
- Deviations: none. Out-of-scope noticed: `Request::Status` runs on the worker's main thread, so a slow status (big repo, up to the 10 s auto timeout) delays Head/LineChanges replies of that repo behind it; X1 may want it on its own lane if that shows up.

## Public API
```rust
impl Repo { pub fn status(&self) -> Result<Status>; }
pub const STATUS_MAX_ENTRIES: usize = 100_000;
pub enum FileStatus { Modified, Added, Untracked, Deleted, Renamed { from: PathBuf }, Conflict, Ignored, SubmoduleChanged }
pub struct StatusEntry { pub path: PathBuf, pub status: FileStatus }   // repo-relative, raw bytes
impl Status {
    pub fn entries(&self) -> &[StatusEntry];                 // git order: tracked by path, untracked, ignored
    pub fn changes(&self) -> impl Iterator<Item = &StatusEntry>; // same order, no Ignored (X7 list)
    pub fn truncated(&self) -> bool;
    pub fn get(&self, rel: &Path) -> Option<&FileStatus>;   // own entry, else Ignored under an ignored folder
    pub fn is_ignored(&self, rel: &Path) -> bool;
    pub fn folder_changed(&self, rel: &Path) -> bool;       // roll-up; Path::new("") = root
}
// worker
Request::Status  ->  Reply::Status(Status)
```
Decisions (code decides, USER-13):
- Command: `git status --porcelain=v2 -z --untracked-files=all --ignored=matching --ignore-submodules=dirty`, auto limits (10 s, `max_output`), on the worker thread / caller's thread, never the UI.
- Ignored: `--ignored=matching` in the same call. Measured on this repo (3.2 GB target/): `--ignored=no` 0.04 s / 15 rows, `matching` 0.01-0.04 s / 31 rows, `traditional` 3.38 s / 87134 rows. An ignored folder is one row; `get`/`is_ignored` answer for anything below it. No extra `check-ignore` call per visible row.
- Submodules: `--ignore-submodules=dirty` on the command line (overrides `submodule.<name>.ignore` from `.gitmodules`), so git never runs `status` inside a submodule with that submodule's config; a submodule shows `SubmoduleChanged` when its checked-out commit moved. Required by `check_args`, so the helper also refuses a status without it.
- XY mapping: any `D` → Deleted; `A` in the index → Added; submodule → SubmoduleChanged; else Modified (M/T). `2` records → Renamed{from} (Deleted when the work tree side is `D`). `u` → Conflict. `? x/` (nested repo) → Untracked folder row without the slash.
- Truncation: output over the cap (local runner or server `GitDone{truncated}`) → `Ok(Status{entries: [], truncated: true})`; more than `STATUS_MAX_ENTRIES` rows → first N kept, `truncated`.
- Roll-up: the ancestors of each changed path (and of a rename's old path) are precomputed into a set: `folder_changed` is O(1); ignored rows never count.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| git runner, limits, cancel | capabilities.md vr-git, `src/exec.rs`, `src/cmd.rs` | reused `Repo::run` (Git::run_ok, check_args, auto limits) |
| remote git path | capabilities.md R13/R19, `vr-remote/src/git.rs`, `vr-server/src/git.rs` | reused `Remote::git_exec()` via `Options.exec`; no proto message |
| `-z` field split, raw paths | `src/parse.rs` | reused `fields`, `path_from`, `parse_err`, `os` |
| background + cache | `src/worker.rs` | new request kind in the existing worker |

## Failure cases
- paths with spaces / newlines / non-UTF-8: `src/status.rs::tests::rename_record_carries_both_paths_with_spaces_and_newlines`, `::non_utf8_paths_keep_their_bytes`, `tests/status.rs::every_kind_of_change_is_reported_per_file`
- renames (`2` lines, two paths): `src/status.rs::tests::rename_record_carries_both_paths_with_spaces_and_newlines`, `::a_rename_without_its_old_path_is_a_parse_error`, `tests/status.rs::every_kind_of_change_is_reported_per_file`
- unmerged `u` lines: `src/status.rs::tests::unmerged_untracked_and_ignored_records`, `tests/status.rs::an_unmerged_path_is_a_conflict`
- submodule states (commit moved / only dirty / added / deleted): `src/status.rs::tests::ordinary_records_map_to_one_status_each`, `tests/status.rs::nested_repositories_and_submodules`
- folder that is itself a nested repo: `tests/status.rs::nested_repositories_and_submodules`
- hostile submodule config / repo config during status: `tests/security.rs::status_never_runs_a_submodule_s_own_filter`, every `check_key` test (read sweep now includes status)
- argv the helper must refuse: `src/read_commands.rs::tests::status_keeps_machine_output_and_never_enters_a_dirty_submodule`, `tests/exec.rs::every_vr_git_call_passes_check_args_and_answers_like_the_local_runner`
- size limit on the answer (huge repo): `tests/status.rs::output_over_the_cap_answers_truncated_not_an_error`, `src/status.rs::tests::entries_over_the_cap_set_truncated`, remote `vr-remote/tests/git.rs::testkit_status_runs_on_the_server_and_truncates_at_the_cap`
- time limit: n-a for a new test — the call goes through the existing runner with the auto timeout (`Repo::run` → `git.auto()`), covered by the runner's own timeout tests
- malformed output: `src/status.rs::tests::malformed_records_are_parse_errors`
- stale cached status after a file event: `tests/status.rs::the_worker_answers_status_off_the_calling_thread`
- remote root: `vr-remote/tests/git.rs::testkit_status_runs_on_the_server_and_truncates_at_the_cap`
- ownership by ID, auth fail-closed, concurrent writer, crash halfway: n-a (read-only query, no records, no writes; `GIT_OPTIONAL_LOCKS=0` keeps status from refreshing the index)

## Tests for the gate
- unit `vr_git::status::tests::*` (8): record mapping, renames, unmerged/untracked/ignored, non-UTF-8, roll-up, entry cap, parse errors.
- unit `read_commands::tests::status_keeps_machine_output_and_never_enters_a_dirty_submodule`.
- `vr-git/tests/status.rs` (6): real repos for every kind, conflict, nested repo + submodules, clean/unborn, output cap, worker request + invalidation.
- `vr-git/tests/security.rs::status_never_runs_a_submodule_s_own_filter` (control springs the trap with plain git first).
- `vr-remote/tests/git.rs::testkit_status_runs_on_the_server_and_truncates_at_the_cap`.

## Red proof (mutations copied to `$TEAM_WS/qa-artifacts/X1a/*.orig`, restored, `cmp` ok)
- (a) `--ignore-submodules=dirty` dropped from `Repo::status` and from the required words → `status_never_runs_a_submodule_s_own_filter` FAILED "the submodule's filter ran during a status read".
- (b) TooLarge mapped back to an error → `output_over_the_cap_answers_truncated_not_an_error` FAILED `TooLarge { cmd: "status", limit: 512 }`.
- (c) rename source not rolled up → `rename_record_carries_both_paths_with_spaces_and_newlines` FAILED `s.folder_changed(Path::new("old dir"))`.
- (d) before `status` was added to `tests/exec.rs`'s sweep, `every_vr_git_call_passes_check_args_and_answers_like_the_local_runner` failed on the unused `status` table row (proves the table-equality guard sees the new entry).

## Commands run (trimmed)
```
run-heavy.sh cargo check -p vr-git -p vr-proto -p vr-server -p vr-remote -p vr-ide --all-targets
  Finished `dev` profile [unoptimized] target(s) in 41.30s   (exit 0, no warnings)
run-heavy.sh cargo test -p vr-git --no-fail-fast            (exit 0)
  lib 39 passed · exec 10 · place 3 · read 14 · security 30 · status 6 · worker 9 · bench 1 ignored
run-heavy.sh cargo test -p vr-remote --test git testkit
  test git::testkit_status_runs_on_the_server_and_truncates_at_the_cap ... ok   (3 passed)
run-heavy.sh cargo test -p vr-server --test git              18 passed
rustfmt --edition 2024 --check <8 changed files>             ok
```
vr-proto untouched (no tests to run). Logs: `$TEAM_WS/qa-artifacts/X1a/{check,test-git,test-remote,test-server}.log`.

## Self-review
- Every failure case in the brief has a test against real git or the parser; the remote path is exercised on the testkit server, not only a fake.
- Allow-list stays tight: bare `status`, `--porcelain` v1, `--ignored=traditional`, `--ignore-submodules=none` and a pathspec are all refused (unit test); the exec table-equality test still proves no unused word.
- `get` returns a `static` Ignored for paths under an ignored folder, so the explorer needs no extra call per row.
- Known limit: a capped status returns no entries at all (the runner and the helper drop output over the cap); the explorer should show nothing rather than wrong marks — `truncated()` tells it.
- Status shares the worker's main thread with Head/LineChanges (noted above for X1).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff only in crates/vr-git and crates/vr-remote/tests; no vr-ide/vr-window file (`git status --short` in worktree) |
| BASE-2 | pass | no new wire message; GitRun contract unchanged; allow-list extended and tested (read_commands unit + exec table test) |
| BASE-3 | pass | red proofs (a)-(d) above, each failing for the guarded reason |
| BASE-6 | pass | comments describe behaviour only (status.rs module doc, read_commands, worker) |
| BASE-9 | pass | status cannot run submodule config (`--ignore-submodules=dirty` required); security.rs control-sprung test |
| BASE-14 | pass | check and test runs as background tasks, output read once |
| BASE-16 | pass | `## Reuse` table: existing runner, exec seam, parse helpers, worker |
| BASE-19 | pass | notes created before the first change |
| BASE-24 | pass | nothing staged or committed |
| BASE-38 | pass | rustfmt run only on the 8 changed files |
| BASE-51 | pass | mutations from copies in qa-artifacts/X1a, restored, `cmp` printed `restored` |
| BASE-54 | pass | target dir and logs only in $TEAM_WS/qa-artifacts/X1a |
| BASE-56 | pass | only the asked API; no UI, no extra request kinds |
| COST-5 | pass | nothing left running (all background tasks completed) |
| COST-8 | pass | Edit/Write and perl -pi only, few turns |
| COST-26 | pass | related runs only: vr-git, vr-remote git testkit, vr-server git |
| COST-31 | pass | `## Failure cases` and `## Self-review` present |
| COST-38 | pass | batch mode: check via run-heavy; brief-listed test commands run |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | ignored mode, truncation, XY mapping and roll-up all decided in code (status.rs), no caller judgment needed |
| USER-21 "Never name the user's other projects, hosts, accounts or company in any file." | pass | none named in code, tests or notes |

n-a: all other BASE and COST rules (no UI, browser, dependency, migration, snapshot, install, commit, long-running server or suite work in this task)


## Fix round 1 (review_X1a.md, base 3f1ae63)
All three findings: fixed.
- F1 (major): `Request::Status { folders: Vec<PathBuf> }` runs on its own lane thread `vr-git-status` (worker.rs: `status_lane`, `Lane` generalised: `running` holds `lane_target()` = file for blame, folders for status). A newer Status of other folders kills the running one; same folders waits (as the blame lane: killing on every file event would starve the answer). Uncached. `Git::auto_cancellable` (exec.rs). `Repo::status_in(folders)`, `Repo::status_in_cancellable(folders, cancel)`, `Repo::status()` = `status_in(&[])` (status.rs). Empty folders on a parent repo scopes to the discovery start folder (`Repo::start()` pub(crate) in repo.rs); root folder or > `STATUS_MAX_FOLDERS` (32) = whole tree; outside = OutsideRepo. Allow-list: `--` added to the status row (read_commands.rs) + tests updated.
- F2 (minor): `2 RD` keeps `Renamed { from }`; new `StatusEntry.missing` (work-tree letter D) so `from` rolls up.
- F3 (minor): known-limit doc on `FileStatus::Modified` (clean filters blanked, index not refreshed).
Tests added: `tests/worker.rs::{automatic_reads_answer_while_a_status_runs, a_status_of_other_folders_cancels_the_running_one}`, `tests/status.rs::{a_parent_repo_status_stays_in_the_opened_folder, a_renamed_file_removed_from_the_work_tree_keeps_its_old_path}`, `src/status.rs::tests::a_rename_gone_from_the_work_tree_keeps_its_old_path`, read_commands status test extended.
- Also: `tests/exec.rs` sweep now issues a scoped `status_in(["a.txt"])` (the table-equality check needs the new `--` word used).
- Decision (user away, code decides): a newer Status of the SAME folders waits for the running one instead of killing it — on a busy work tree (a build writing files) kill-on-every-event would never deliver an answer; the blame lane uses the same rule. Other folders kill it (test). X1 should still debounce Status requests after file events.
- Reply per finding: F1 fixed (own lane + parent-repo scope via `--` pathspec) · F2 fixed (`Renamed{from}` kept, `StatusEntry.missing`) · F3 fixed (documented on `FileStatus::Modified`; no allow-list change).
- Also noted for X1/X7: `git rm --cached f` gives two rows for `f` (`1 D.` and `? f`); `get` returns the later (Untracked), `changes()` lists both.

Red proof (copies `$TEAM_WS/qa-artifacts/X1a/{worker,status}.rs.r1`, restored, `cmp` ok):
- Status routed back to the main lane → `automatic_reads_answer_while_a_status_runs` and `a_status_of_other_folders_cancels_the_running_one` FAILED.
- Parent-repo scope disabled → `a_parent_repo_status_stays_in_the_opened_folder` FAILED.
- `RD` back to `Deleted` → `a_renamed_file_removed_from_the_work_tree_keeps_its_old_path` and `status::tests::a_rename_gone_from_the_work_tree_keeps_its_old_path` FAILED.

Commands (trimmed):
```
run-heavy.sh cargo check -p vr-git -p vr-server -p vr-remote -p vr-ide --all-targets   exit 0, no warnings
run-heavy.sh cargo test -p vr-git --no-fail-fast   lib 40 · exec 10 · place 3 · read 14 · security 30 · status 8 · worker 11 — all ok
run-heavy.sh cargo test -p vr-remote --test git testkit   3 passed
run-heavy.sh cargo test -p vr-server --test git          18 passed
rustfmt --check on changed files                          ok
```
Files changed this round: crates/vr-git/src/{status.rs, worker.rs, exec.rs, repo.rs, lib.rs, read_commands.rs}, crates/vr-git/tests/{status.rs, worker.rs, exec.rs}.
Rule compliance rows touched: BASE-3 (red proofs above), BASE-51 (copies restored), BASE-9 (pathspec stays under `path_ok`; required words unchanged). Nothing left running.

DONE X1a

## Quick pass 1 (review_X1a.md re-check minor)
Pick proof on team/x1aqp (from team/ux4): `cargo check --workspace --all-targets` exit 0, no warnings; `cargo test -p vr-git` all ok (lib 40, exec 10, place 3, read 14, security 30, status 8+1); `-p vr-remote --test git testkit` 3 passed; `-p vr-server --test git` 18 passed. The pick broke nothing.

Minor fixed: in a parent repo, more than `STATUS_MAX_FOLDERS` folders no longer widen to the whole work tree. Choice: split into several `git status -- <=32 folders>` calls and merge (dedup by path, truncated/over-cap -> empty truncated Status). A non-parent repo keeps the whole-tree fallback. Code: `Repo::status_with` + new `status_chunk`, `status_scope` cap check now `&& !self.is_parent_repo()` (crates/vr-git/src/status.rs); doc on `status_in` updated.
Test (red->green): `tests/status.rs::a_parent_repo_status_of_many_folders_never_widens_past_them` (33 folders, lists nothing outside them). Red proof: cap check back to unconditional -> test FAILED (copy `$TEAM_WS/qa-artifacts/X1a/status.rs.q1`, restored, `cmp` ok). After: status 9 passed, vr-git suite ok. rustfmt ok.
Rule rows touched: BASE-3 (red proof above), BASE-51 (restored), USER-13 (chunking decided in code). Nothing left running.

## Quick pass 2
(1) Fixed: `Repo::status_with` (crates/vr-git/src/status.rs) now skips only paths taken from an EARLIER group (`earlier` snapshot per group), so two rows of one path inside a group (`git rm --cached f`: deleted + untracked) survive like in a single call. Test `tests/status.rs::a_chunked_parent_repo_read_keeps_both_rows_of_a_path` (33 folders, parent repo, compared with a one-folder read). Red proof: dedupe back to the running set -> test FAILED (copy `$TEAM_WS/qa-artifacts/X1a/status.rs.q2`, restored, `cmp` ok); green after.
(2) Documented on `Status` and `changes()`: order holds within each group, groups follow one another, earlier-group paths are skipped, and the automatic-read timeout applies per group.
Commands: `cargo test -p vr-git --no-fail-fast` all ok (lib 40, exec 10, place 3, read 14, security 30, status 10, worker 11); rustfmt ok. Rule rows touched: BASE-3, BASE-51. Nothing left running.
