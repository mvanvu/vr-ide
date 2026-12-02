# P2-8b Verdict and merge gates — developer notes

Worktree: .claude/worktrees/p2-8b (branch team/p2-8b, from master 3421110).

## Progress
- step 0: read row, plan "Git writes"/AC-O4, SEC-O1/O2, notes P2-4/P2-8a/P2-0/P2-5/P2-7, review_P2-8a #11/#12.
- step 1: merge.rs (verdicts, prepare/run, recovery, cleanup) + tests; board.rs Runtime fields; vr-git-write `parents` read.
- step 2: tools.rs report_verdict / merge_task (merge job thread, heavy gates), SETTABLE without `done`; lifecycle rider #12.
- step 3: tests + guard green via run-heavy; target-p28b deleted; nothing staged.

## Changes
- crates/vr-ide/src/orch/merge.rs (was a stub):
  - `report_verdict(boards, id, VerdictKind, text)`: APPROVED / CHANGES_REQUESTED → `runtime.review`, QC_PASS / QC_FAIL → `runtime.qc`, each `{verdict, commit = runtime.commit, text (≤ 8000 chars, data only, never rendered into the markdown), at}`; refused without a task commit and on done/dropped/split/merging rows.
  - `needs_qc(row)`: QC_PASS required unless Tags has `light` (light tier); `security` always requires it.
  - `prepare(git, boards, id)`: refuses done/dropped/split, Files problems, branch != team/<id>, worktree != .claude/worktrees/<id>, no commit, missing/stale verdicts (must be on runtime.commit); calls `TaskGit::branch_scope_ok` (must pass) and requires its tip == the reviewed commit (#11); re-checks the row under the store lock, then writes status `merging` + `runtime.merge{phase building, tip, prior status}`.
  - `run(...)`: per attempt (≤ 1 + MAX_RETRIES=2): base = master oid → persist building → `checkout_detach(base)` in `_integration` (on failure `merge_abort` then retry: a half merge left by a crash) → `merge_no_ff(team/<id>)` → the merge's parents must be exactly `[base, tip]` (a commit made after the scope check is never merged) → persist gating(gated oid) → gates in the integration worktree → persist gated → master still == base (else rebuild) → `ff_only(master, gated)` (NotFastForward → rebuild; WrongHead/Dirty surfaced, row back to prior status; HeadMoved → row stays merging). Conflict → `merge_abort` + reset, row `fix (merge conflict)`; failing gate → integration reset to master (the merge is already committed detached, so `merge_abort` does not apply there), row `fix (merge gate failed)` with `runtime.merge{phase failed, tail ≤ 16 KiB}`. Any refusal before the ff puts the row back to its prior status and clears the merge state.
  - `finish`: persist merged → `runtime::cleanup_worktree` → `worktree_remove` (vr-git-write, USER-8) → `branch_delete` (`-d`, merged) → status `done`, runtime.worktree cleared. Failures after the ff never restore the prior status; the error says "master holds the merge ..., call merge_task again".
  - Restart: `runtime.merge` survives on the row. A later merge_task with phase `merged`, or phase `gated` and master == gated oid, goes straight to cleanup + done (no gate rerun, `builds: 0`, `recovered: true`); any other leftover redoes the build. "Already up to date" (task commit already in master) also finishes.
  - `release(boards, id)` for a prepared merge that never ran.
- crates/vr-ide/src/orch/tools.rs: `Kind::ReportVerdict`, `Kind::MergeTask` (leader only). merge_task: refuses without a verified `guard` command; runs `prepare` in the call, then `run` in a thread (`MergeJob`, one per ToolEnv, since the integration worktree is shared); answers with the result or a `merge-<id>` handle (ToolResult::handle) — calling merge_task again for the row waits for it; a second row's merge is refused while one runs. `HeavyGates`: profile/local.md `guard` then the first of `post merge tests` / `post-merge tests` (local.md `cmd_post_merge_tests`) in heavy slots via the existing `drive` (cwd = `_integration`, which keeps its own target/). `heavy_commands`/`display_of` helpers share the one marked HeavyCommand line (place_audit count unchanged). P2-7 TODO resolved: `done` removed from SETTABLE (only merge_task writes it); board_set_status refuses a row whose merge job is running; a `merging` row left by a restart can still be moved. Existing tests updated (`done` → `review`, done stood in by a store write; socket tool list).
- crates/vr-ide/src/orch/lifecycle.rs: rider #12 — when HEAD != expected but HEAD is exactly one commit on top of it (parents == [expected]) and the branch passes branch_scope_ok, the commit is recorded (taken over) instead of wedging the row; else the old refusal (now with the scope reason). record_commit also clears review/qc. `pub(crate)` accessors `writer()`, `main()`, `branch_of`, `board_of`, `position`, `files_problem`, `now`.
- OUT OF LIST (disclosed, needed): crates/vr-ide/src/orch/board.rs — `Runtime.{review, qc, merge}` + `Verdict`, `MergeState` (serde default/skip, old JSON loads); crates/vr-git-write/src/lib.rs — READ-ONLY `parents(&Oid)` (`rev-list --parents --max-count=1 --end-of-options <oid>`, commit_exists first, own runner) + test `parents_names_both_sides_of_a_merge` in tests/write.rs. No write verb changed.

## Decisions (for the leader)
- QC need is read from Tags (`light` without `security` = no QC); there is no other per-row QC flag on the board.
- Rows with no git work cannot become `done` through the tools any more (only merge_task writes it); prose fallback / markdown edit still can.
- Post-merge tests run only when the profile has a verified `post-merge tests` row or local.md `cmd_post_merge_tests`; the vr-ide profile has neither today (its full test row is provisional), so only the guard gates until one is added.
- HEAD/dirty checks of the main worktree happen at the ff (vr-git-write has no public main-HEAD read), so a wrong HEAD is found after the gates ran.

## Evidence
- `run-heavy.sh cargo test -p vr-ide --lib -- orch::merge orch::tools orch::lifecycle place_audit` → `50 passed; 1 failed` before the #12 test; the one failure is `orch::tools::tests::a_huge_command_line_never_costs_a_run_its_exit_or_log` (E2BIG in the shim test transport), the known master failure owned by P2-7-fix (board note 00:44), unrelated to this row. Final run with the #12 test `a_lost_commit_record_is_taken_over_after_a_restart` (lost record taken over by a new TaskGit; two foreign commits still refused): `51 passed; 1 failed` (same known failure).
  - merge (11): happy path (master = merge with parents [old master, task commit], revision +6 = merging/building/gating/gated/merged/done, gate 1 run in `_integration` seeing a2, build output deleted, worktree removed, team/T1 deleted, second merge refused); failing gate (master unchanged, integration back on master, row `fix (merge gate failed)`, tail ≤ 16 KiB kept, revision +4, fix commit clears verdicts); conflict (fix, no gate run, integration clean); dirty main → `Dirty`, other branch / detached → `WrongHead`, master and prior status kept; race → 2 builds, merge's first parent = the raced commit; keeps moving → refused after 3 builds, master has only the other work; scope violation (extra.txt) and an in-scope commit after the reviewed one refused with no integration worktree made, revision unchanged; verdict missing / CHANGES_REQUESTED / no QC_PASS / QC_FAIL / stale-commit QC refused (revision only +verdicts), light row merges without QC, light+security does not; restart mid-build (row merging, integration mid-conflict) → aborted and redone by a new TaskGit, done; restart after the ff (post-merge hook + flaky board, row left merging/gated) → new process finishes cleanup + done with 0 builds, gate not rerun.
  - tools: `verdict_and_merge_tools_gate_the_merge_and_write_done_only_through_it` (worker refused both tools; `done` invalid for board_set_status; post-merge gate script failing → fix with `gate step 2/2 ... FAILED` tail, master unchanged; fixed → done, worktree gone; both gate runs in `_integration`; no guard → refused).
- `run-heavy.sh cargo test -p vr-git-write` → 9 + 36 passed. `cargo test -p vr-ide --lib -- orch::board orch::store` → 49 passed.
- Guard via run-heavy → exit 0 (1m 34s; rerun after the last test edit: 2m 50s, exit 0).
- Temp repos only (`vr-p2-8a-lifecycle-*`, auto-removed, 0 left); no git write on the real repo; target-p28b deleted; nothing staged; nothing left running.

## Rule compliance
| Rule | Status | Note |
|---|---|---|
| BASE scope | pass (disclosed) | merge.rs, tools.rs; lifecycle.rs (rider #12, accessors), board.rs fields, vr-git-write read `parents` |
| BASE-10 related tests | pass | orch::merge orch::tools orch::lifecycle place_audit, orch::board/store, vr-git-write |
| BASE-14/15 | pass | background runs by notification; no pkill; own pids only |
| BASE-17 | pass | no new package |
| BASE-19 notes | pass | this file |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 guard | pass | via run-heavy, exit 0 |
| COST / USER-8 | pass | heavy runs via run-heavy; gates in heavy slots; cleanup_worktree + worktree_remove after merge; target-p28b deleted |
| AC-O4 | pass | verdict → merge in integration → guard + post-merge gates → ff; failing gate leaves master, row in fix |
| SEC-O1 | pass | all writes via vr-git-write verbs; new read via its runner; no git argv in vr-ide production code |
| SEC-O2 | pass | ff-only after gates; HEAD/master-unchanged checks; dirty surfaced, never forced; race rebuild ≤ 2 |
| SEC-O6 | pass | verdict text stored as data, never rendered into the table |

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings

## Round 1 (review_P2-8b.md: M1-M4 major, m5-m8 minor, n9-n11 nit)
| Finding | Fix | Test |
|---|---|---|
| M1 deadlock | One lock order: `env.merge` is never held while the store is. board_set_status reads `merge_running` before `commit_row`. merge_task reserves its job slot, drops `env.merge`, then runs `prepare` (store). A refusal finishes the job and frees the slot. | `merge_task_and_board_set_status_never_deadlock` (two threads, 100 calls each, 60 s recv timeout; slot free at the end) |
| M2 post-merge tests | `CommandBook::post_merge_key`: a verified `post-merge tests` / `cmd_post_merge_tests`, else the profile's `test (full ...)` row. If none is verified, merge_task refuses and names the row and its status (never merges on the guard alone). A leading `$TEAM_BIN/run-heavy.sh` is dropped (split_command). Results carry `gates` (commands run). | tools test: no row → refused; provisional full-test row → refused naming it; verified → resolves to `cargo test --workspace`; merged result has 2 gates |
| M3 integration cleanliness | vr-git-write reads `integration_status()` and a new verb `integration_restore(oid)`: `checkout --force --detach` + `clean -f -d`, only in the `_integration` linked worktree, after `merge --abort` if needed; ignored `target/` kept. `detach` restores when the tree is dirty or the checkout fails, and the tree must be clean afterwards (else Err). After the gates, a dirty tree counts as a gate failure, with the file list in the tail. A failed reset is reported in the Fix tail / Err text, never `let _`. | `a_gate_that_dirties_the_integration_worktree_fails_and_never_wedges_the_next_merge`, `a_restart_mid_build_...`, vr-git-write `integration_status_and_restore_recover_a_dirty_integration_worktree` (plain folder at the path refused, not cleaned) |
| M4 verdict commit | report_verdict takes a required `commit` (full oid or ≥ 12 hex digits, case-insensitive) and refuses unless it names `runtime.commit` | `a_verdict_names_the_commit_it_judged`; tools test: a verdict for the replaced commit is refused |
| m5 up to date | That path requires `is_ancestor(tip, base)`, else it refuses ("no longer holds the reviewed commit"); no done, worktree and branch kept | `up_to_date_finishes_only_when_the_reviewed_commit_is_in_master` |
| m6 panic | `guarded()` (catch_unwind) in the merge thread: the job always finishes with an error; the row keeps its merge state for recovery | `a_panicking_merge_job_finishes_with_an_error` |
| m7 conflict way out | Fix result `next` hint: set in progress, `git merge master` in the task worktree, resolve, commit. commit_task now takes over a two-parent commit [recorded, M] when M is in master: M becomes `runtime.base`, so the scope stays the task's own changes (`taken_over: true`). A merged side branch not in master is refused. | `a_conflicted_row_gets_out_by_taking_master_into_its_branch` (conflict → resolve → take over → merge → done) |
| m8 main before gates | vr-git-write reads `main_head()`, `main_changes()`, `diff_files()`. prepare refuses a main worktree off master. Before the gates, each build refuses WrongHead, or Dirty when a local change touches a file the merge brings (unrelated local changes do not block). ff_only still checks. | dirty/other-branch/detached test: 0 gate runs; an unrelated local edit merges and is kept |
| n9 stale result | Tool description: a finished result is answered once, to the next merge_task for that row | — |
| n10 takeover visible | `Committed.taken_over`, `taken_over` in the commit_task result | lifecycle #12 test, conflict test |
| n11 parents check | — | `a_commit_on_the_branch_after_the_scope_check_is_never_merged` (prepare → late in-scope commit → run refused, master/integration unchanged, prior status) |

Files this round: crates/vr-ide/src/orch/{merge.rs, tools.rs, lifecycle.rs}, crates/vr-git-write/src/lib.rs, crates/vr-git-write/tests/write.rs.
SEC-O1 delta (for the reviewer): `integration_restore` is a forced checkout plus clean, confined to the vr-ide-owned `_integration` linked worktree (`linked_worktree(Kind::Integration)`). It never touches the main worktree or a task worktree, and does no reset/push/add -A. It is the only way to recover that worktree with no manual step.

### Round 1 evidence
- `run-heavy.sh cargo test -p vr-ide --lib -- orch:: place_audit` → `test result: ok. 220 passed; 0 failed; 4 ignored`.
  - Two earlier runs each had one different failure in `orch::runtime::tests` (`a_write_right_after_a_reload_is_seen_on_the_next_pass`, `the_periodic_reload_never_waits_for_a_writer`). These are timing tests on runtime.rs, which this row does not touch. `orch::runtime` alone passed 15/15 three times, and the final full run passed. Probably load-sensitive (both heavy slots were busy with other worktrees); worth a look by runtime's owner.
- `run-heavy.sh cargo test -p vr-git-write` → 9 + 38 passed.
- Guard via run-heavy → `Finished dev profile ... in 1m 22s`, exit 0. target-p28b deleted; nothing staged; no git write on the real repo.

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
