# Review P2-8b — report_verdict / merge_task (round 0)

Reviewer: opus (read-only). Branch team/p2-8b (`git diff master...HEAD`, 5caab37 + master merge 9585d57).
Scope read: orch/merge.rs (all), tools.rs (diff), lifecycle.rs (diff + commit_task / branch_scope_ok), board.rs (diff), vr-git-write `parents` + the verbs merge.rs calls (checkout_detach, merge_no_ff, merge_abort, ff_only, worktree_remove, branch_delete, changed_between), runtime::cleanup_worktree.

## Verdict: CHANGES_REQUESTED

Counts: 0 blocker, 4 major, 4 minor, 3 nit.

What holds (checked, no finding):
- Master moves only through `ff_only(master, merged)` after `gate.passed`; every failing/skipped/errored gate path (`steps()` error, refused command, `drive` ending with no result, exit != 0, stalled, slot wait failure exit 126/75/124) yields `passed: false` → `fix`, never an ff. Empty step list fails closed.
- `git merge --ff-only <oid>` is an effective compare-and-swap: a master that moved after the `branch_oid` check gives NotFastForward → rebuild; rebuild bounded to 1 + MAX_RETRIES = 3 builds. HEAD symbolic-ref checked inside ff_only right before the merge and re-read after (HeadMoved keeps the row merging).
- The merge takes exactly the scope-checked tip: `branch_scope_ok` is always called in `prepare`, its tip must equal the reviewed commit (#11), and the merge commit's parents must be exactly `[base, tip]`, so a commit landing on the branch after the check is never merged.
- Verdicts are stored per commit and `record_commit` clears them; `prepare` re-checks commit + verdicts under the store lock before writing `merging`; commit_task refuses `merging` rows.
- Restart: phase `merged`, or `gated` with master == gated, finishes without regating; a `gated` phase whose master later moved on rebuilds and hits "Already up to date" → finish (no double merge). A half merge in `_integration` is aborted by `detach`.
- Cleanup: `cleanup_worktree` (refuses the integration worktree, symlinks, non-linked paths) then `worktree_remove` without `--force` (a dirty task worktree, e.g. left-out files, is kept and reported), `branch -d` only after the worktree is gone. Gate tail stored in `runtime.merge.tail` as data, JSON-only.
- #12 takeover is narrow (exactly one non-merge commit on the recorded one, whole branch in scope, verdicts cleared).

## Findings

1. **Major — lock-order deadlock between merge_task and board_set_status.** `tools.rs:1749` takes `env.merge` and keeps it across `merge::prepare` (`tools.rs:1775`), which takes `env.boards` (with_store). `board_set_status` runs its closure inside `commit_row` → `with_store` (holds `env.boards`) and calls `self.merge_running()` (`tools.rs:1438`), which takes `env.merge`. MCP calls run on their own threads, so a leader issuing both in parallel (e.g. after a restart: merge_task on a row left `merging` + board_set_status on any `merging` row) deadlocks both threads while `boards` is held — every board tool then hangs. Fix: in board_set_status compute `merge_running(feature, id)` before `commit_row` (id comes from args), or in merge_task reserve the slot with the job first, drop `env.merge`, then prepare (clear the slot on refusal). Add a test that runs both concurrently.

2. **Major — post-merge tests silently skipped when no `post-merge tests` row exists (AC-O4 / plan "Git writes").** `HeavyGates::steps` (`tools.rs:1618`) adds post-merge tests only when the profile/local.md names them; vr-ide has none, so merges are gated on fmt+clippy only, while the plan and AC-O4 say "runs the guard and post-merge tests" and the P1 flow runs the full test suite after each merge. The result JSON (`merge_json`) also does not say which gates ran, so the leader cannot see the skip. Fix: default the post-merge gate to the profile's test command (the `test (full …)` row, or the `tests:` field) when no explicit row exists; when that is provisional or missing, refuse merge_task with a message naming the row to verify (or accept an explicit `cmd_post_merge_tests: none` opt-out in local.md). Strip a leading `$TEAM_BIN/run-heavy.sh` from the row before running it in a heavy slot (nesting it inside a held slot can wait on itself with 1 slot). Return `gates: [display…]` in the Merged/Fix result.

3. **Major — integration worktree cleanliness is never checked; gates can test a tree that is not the gated oid, and a dirty tree wedges later merges.** `checkout_detach` is unforced and nothing runs `status` in `_integration`. If a gate writes tracked files (snapshot/fixture rewrite, a code generator, a build.rs) or leaves untracked non-ignored files: (a) after a failed gate `let _ = detach(git, &base)` (`merge.rs:564`) may fail and is ignored, and every later `detach` then fails (merge_abort has nothing to abort) → all merges refused until manual cleanup; (b) when checkout succeeds the modifications are carried into the next build, so the next gates run on `merged + leftovers`, not on the oid that gets fast-forwarded. Same for leftovers from a gate killed by a vr-ide exit before a restart. Fix: add a read-only `integration_status()` (porcelain, untracked included, ignored excluded) to vr-git-write; require it empty before `merge_no_ff` and again after the gates (a non-empty tree after the gates = gate failure with the file list in the tail); surface a failed detach in the Fix/Err result instead of `let _`.

4. **Major — report_verdict binds to whatever commit is current at report time, not the commit that was reviewed.** `merge::report_verdict` (`merge.rs:122`, tool `tools.rs:1701`) takes no commit: if commit_task lands a new commit between the reviewer reading commit A and the leader reporting APPROVED, the verdict is stored on unreviewed commit B and merge_task accepts it. Fix: add a required `commit` argument (full oid or ≥ 12-char prefix) to report_verdict, refused unless it matches `runtime.commit`; reviewers' notes already carry the reviewed commit.

5. **Minor — "Already up to date" finishes without checking the reviewed tip is in master.** `merge.rs:540`: `merged == base` → `finish` (row done, worktree removed, `branch -d`). `prepare` checked tip == commit, but if the branch is moved back to an ancestor of master between prepare and the merge (reset by hand or by a hook), git reports up to date, the row becomes done and `branch -d` deletes the only ref to the reviewed commit. Fix: on this path require `plan.tip` to be an ancestor of `base` (a read `is_ancestor` in vr-git-write), else refuse as "branch moved".

6. **Minor — a panicking merge thread wedges the merge slot.** If `merge::run` panics in the `vr-tool-merge-*` thread (`tools.rs:1797`), `job.finish` never runs: merge_task for that row returns a handle forever, other rows are refused ("still running"), and board_set_status refuses the row. Fix: a drop guard (or `catch_unwind`) in the thread that finishes the job with an error and leaves the row for merge_task recovery.

7. **Minor — merge-conflict `fix` has no way out through the tools.** A conflict sets `fix (merge conflict)`, but resolving needs master merged into the task branch, which commit_task cannot record (takeover requires one parent) and `branch_scope_ok` refuses (two-tree diff from `runtime.base` then includes master's files). State in the result/notes what the leader does (restart the task from current master, or a later row adding a rebase/rebase-base verb) and record it in the plan; otherwise a conflicting row is stuck.

8. **Minor — HEAD/dirty of the main worktree known only after the gates.** Disclosed in notes: WrongHead/Dirty is found by `ff_only` after a full heavy gate run. Fix (cheap): a read-only `main_head()` in vr-git-write checked in `prepare` too (ff_only keeps its own check for the TOCTOU).

9. **Nit — merge_task returns a stale uncollected result.** When the previous job for the same row finished and its result was never collected, the next merge_task for that row returns the old result instead of starting a new merge; a different row's merge overwrites it silently. Acceptable (board has the outcome); say so in the tool description.

10. **Nit — #12 takeover is not visible in the result.** `commit_task` returns a `Committed` indistinguishable from a normal one when it adopted a hand-made commit (possibly made with hooks skipped). Add `taken_over: true` so the leader can tell the reviewer.

11. **Nit — no test for the parents check.** The "branch moved after the scope check" branch (`merge.rs:545`) is not exercised (the prepare-time tip check is). Add a test with a Gates/hook stub that commits on the branch between prepare and run.

## Decision check: "only guard gates when no post-merge test row"
Not accepted (finding 2). The plan's merge flow and AC-O4 name guard + post-merge tests as the gates; the profile already has a test command (`tests: cargo test`, full-test row provisional). Default to it and fail closed (refuse with a clear message) when it is not verified, rather than silently merging on fmt+clippy.

## Other decisions
- `done` only via merge_task: fine (prose path unaffected).
- QC required unless `light` without `security`: fine, stricter than AC-O4.
- Handle + second call waits: fine (subject to findings 1, 6, 9).

## Tests run (worktree, CARGO_TARGET_DIR=target-rev via run-heavy.sh, deleted after)
- `cargo test -p vr-ide --lib -- orch:: place_audit` → 213 passed, 0 failed, 4 ignored (exit 0; the earlier known huge-command-line failure is fixed by the master merge).
- `cargo test -p vr-git-write` → 9 + 36 passed (exit 0).
- target-rev deleted; worktree left clean; no git write.

## Round 1 (9dea35d)

### Verdict: APPROVED (2 new minor / 1 nit, none blocking; take them as riders or later)

| Finding | Status | Checked |
|---|---|---|
| M1 deadlock | fixed | board_set_status reads `merge_running` before `commit_row`; merge_task reserves the slot, drops `env.merge`, then `prepare`; a refusal finishes the job and frees the slot. `env.merge` is never held while the store is. Concurrency test present. |
| M2 post-merge tests | fixed | `post_merge_key`: an explicit row, else `test (full …)`; not verified → merge_task refused, naming the row. A leading run-heavy.sh is stripped. `gates` returned in both results. |
| M3 integration cleanliness | fixed | `detach` restores when the tree is dirty or the checkout fails, then requires a clean status. After the gates, a dirty tree counts as a gate failure (file list in the tail). Reset failures are reported via `reset_note`. |
| M4 verdict commit | fixed | `commit` is required (12–64 hex digits, prefix match on `runtime.commit`); a verdict for a replaced commit is refused. |
| m5 up to date | fixed | `is_ancestor(tip, base)` is required before `finish`. |
| m6 panic | fixed | `guarded()` uses catch_unwind; the job always finishes and the row keeps its merge state. |
| m7 conflict exit | fixed | see the scope analysis below |
| m8 main before gates | fixed | `prepare` and each build check `main_head`. Dirty means a local change to a file the merge brings (untracked files included). ff_only still checks. |
| n9 / n10 / n11 | fixed | tool description; `taken_over` in the result; parents-check test |

**SEC-O1 `integration_restore` (forced checkout + `clean -f -d`): confined, OK.**
- The path is fixed (`integration_path()` = `<root>/.claude/worktrees/_integration`), never caller-supplied.
- `check_worktrees_dir` refuses a symlinked or non-directory `.claude` or `.claude/worktrees`.
- `linked_worktree(Kind::Integration)`:
  - `existing_dir` uses `symlink_metadata`, so a symlink at `_integration` is refused.
  - git's toplevel must equal the canonical path, so a plain folder (where git would climb to the main tree) is refused, and the test proves the folder is left intact.
  - The common dir must equal this repo's (another repo is refused), and git-dir != common (the main worktree is refused).
  - The canonical name must be `_integration`. Task worktrees cannot sit there: `worktree_add` takes `worktree_path(.., false)`, which refuses that name.
- So the verb cannot reach the main tree or a task worktree. `clean -f -d` has no `-x` (ignored `target/` kept) and only one `-f` (nested repos are not removed). There is no reset, push, add or GIT_* env, and the own-runner hardening stays. The only gap left is a same-user path swap between the check and the git call, which is out of scope per the threat model.

**m7 conflict exit vs branch scope: sound.** The takeover accepts a two-parent commit `[expected, m]` only when parent 0 is the recorded commit and `m` is an ancestor of master. `m` becomes `runtime.base`, so the scope is `diff(m, H)`: exactly the task's changes plus the conflict resolution relative to master. A resolution that edits or reverts master files outside Files shows up there and is refused (no board write). The other cases fail closed:
- Reversed parent order, octopus merges and side branches not in master are refused.
- An old `m` only widens the diff.

Verdicts are cleared, so the resolution is reviewed again, and `taken_over: true` is surfaced. Then merge_task scope-checks against the new base, and the integration merge's parents check still applies.

### New
12. **Minor — integration HEAD not re-checked after the gates.** `merge.rs` run_steps checks `integration_status()` (tree vs HEAD) after `gates.run`. A gate that commits or checks out inside `_integration` leaves a clean tree on a different HEAD, so the gates tested a tree that is not `merged`. The ff still moves to `merged`, so nothing ungated lands, but the gate result no longer proves that commit. Fix: a read `integration_head()` and require it == `merged` before PHASE_GATED; else treat it as a gate failure and restore.
13. **Minor (not this row) — flaky `orch::runtime::tests::a_write_right_after_a_reload_is_seen_on_the_next_pass`.** It failed 1/1 in the full orch run and 1/3 run alone (runtime.rs line 962; this branch does not touch runtime.rs). Likely mtime/stamp granularity. Hand it to the P2-0 owner. It will also redden master's post-merge suite now that post-merge tests are required.
14. **Nit** — `main_ready` failure path: `let _ = reset_note(..)` drops a reset failure; append it to the error as on the other paths.

### Tests (run-heavy, CARGO_TARGET_DIR=target-rev, deleted after)
- `cargo test -p vr-ide --lib -- orch:: place_audit` → 219 passed, 1 failed (the runtime flake, #13), 4 ignored. `orch::runtime` reruns alone: fail, pass, pass.
- `cargo test -p vr-git-write` → 9 + 38 passed.

## P2-8c (c87914e, team/p2-8c) — findings #12 and #14

### Verdict: APPROVED (0 findings)
- **#12 fixed.** `integration_moved(git, merged)` requires the `_integration` HEAD == the gated oid **and** a clean status. It runs twice:
  - right after the gates; a failure there gives `fix (merge gate failed)`;
  - again right before `ff_only`, after the master-unchanged check; a failure there gives `fix (integration worktree changed before the fast-forward)` and a reset, and master stays untouched.
  - A HEAD that names no commit fails closed. The ff still targets the `merged` oid, so only the window between this last check and the ff remains; that window is inherent and harmless, since the gated oid is what lands.
- **`integration_head()` is read-only and hardened.** It runs only `rev-parse --verify --quiet --end-of-options HEAD^{commit}` through the own runner, with the same confinement as `integration_status`: `check_worktrees_dir` plus `linked_worktree(Kind::Integration)` (no symlink, own toplevel, same common dir, not the main worktree, name `_integration`). The result is parsed through `Oid::new`. No write and no index lock.
- **#14 fixed.** The `main_ready` failure now carries the reset note instead of dropping it.
- **tools.rs test fix is correct.** `Role::Worker` gains `agent: Agent::Developer` to match the P2-12a role shape. The test only, no production change.
- **Tests:** two new merge tests: a gate that commits leaves a clean tree on another HEAD, and a file write or HEAD checkout between the gated phase and the ff (TouchOnGated board hook). Both end in fix with master unchanged, the integration worktree clean, and the next merge passing.

### Tests (run-heavy, CARGO_TARGET_DIR=target-rev, deleted after)
- `cargo test -p vr-ide --lib -- orch::` → 223 passed, 0 failed, 4 ignored. The runtime flake (#13) did not show this run.
