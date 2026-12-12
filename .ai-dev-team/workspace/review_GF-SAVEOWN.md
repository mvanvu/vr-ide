# Review GF-SAVEOWN — APPROVED

Diff: `git -C .worktrees/saveown show 56542018` (2 files, on afbed9ba). Read by hand; no cargo run (USER-20).

## Findings
None (no blocker, major or minor).

## GF-SAVERACE minor findings
1. `Place` comment (dialog_tests.rs:577-584): fixed. It no longer says held runs race the commit. It now says the held version is complete before the save's own freshness check, so the save is refused there. That holds for all four paths: `save_to_own_path(true)` compares the stamp before `write_to` (vr-core document.rs:713-727), and the other three were already checked in GF-SAVERACE.
2. `Before` fallback (dialog_tests.rs:711, :747): fixed. `swept_refused` is copied before the held loop, and the fallback runs when it is 0. Held refusals no longer hide `Before`. The comment at :737-739 says why and is accurate. It was reworded after green.log; `diff` against `dialog_tests.rs.fixed` shows a comment-only change.

## Test oracle (save to the document's own path)
No assertion was removed or weakened. The only flag flip is `held false → true` (:822), which adds 8 held runs per writer mode. Each held run asserts `!ok`, that the seam fired, that the version began inside Enter, and every per-run check. The fallback condition now fires in at least as many cases as before.
1. **Lost write**: caught on every run under any load. The held hook writes v1 after Enter → `answer_save_as` → `is_own_path` → `save_doc`, and before `doc.save()`. A save that ignores the snapshot fails `!ok` and `assert_no_lost_write_swapping`. In mutation-held.log (sweep emptied, `save` → `save_overwrite`) 4/4 runs are red at testutil.rs:359 in the first held run, idle and under load. So the held runs catch it on their own.
2. **Refusal not shown**: still caught. `asks_again || told_of_copy` runs on every refusal. A held refusal goes through `ChangedOnDisk` → `prompt_external_change(…, true)` = `is_external(app, true)`.
3. **Torn file**: still caught. `assert_exchange_proofs_known` and `assert_no_lost_write_swapping` run on every run, unchanged.
4. **Test silently no longer racing**: still caught. "never reached the commit seam" and "began outside Enter" fail loudly. `raced > 0` is kept, and the sweep count is still printed.
5. **Window inside `write_atomic`** (after the stamp check, before the swap): not caught deterministically at App level, the same as GF-SAVERACE item 5 and as before this task. vr-core pins it for Save with hooks: `save_never_replaces_in_place_write_at_swap`, `…renamed_in_version_at_swap`, `…file_created_at_swap` (document.rs:1815-1842), and the BeforeRename stage tests.

## Seam safety
- **cfg(test) only**: the call sits in a `#[cfg(test)] { }` block (file.rs:157-160), and `mod seam` is `#[cfg(test)]`. Release `save_doc` is token-identical to afbed9ba. The block does not call `commit_error()`, so `fail_next_commit` (dialog_tests.rs:1241, :1257) keeps its meaning: neither test does a `save_doc` between arming and its Replace / Keep mine commit.
- **No cross-path firing**: the only `on_next_commit` user is `race_enter_on` (:622). It registers after `prepare` (keep_mine's ctrl+s in `prepare` runs before it), so the hook covers only the one Enter. Checked every `save_doc` caller in that Enter's reach:
  - `save` (:54) and `save_as` with an argument (:299) are not reached by Enter.
  - `answer_save_as` (:347) is the own-path branch, which is the intended path.
  - `answer_close` (:671) and `answer_deleted` (:890) are other dialogs.
  - app.rs:114, app_workspace.rs:750 and lifecycle.rs:701 are quit, close and remote flows.
  - Replace and save_as_new go to `save_as_doc` → `injected_commit_error`.
  - Keep mine goes to `answer_external_change` → `keep_mine` → `injected_commit_error`.
  None of the other Enter paths reaches `save_doc` first. A wrong firing would also fail their held `!ok` or "began outside Enter" asserts, and green.log shows them passing.
- **No leak across parallel tests**: the hook is `thread_local!` and is taken before it runs. It stays registered only when the run is already failing.

## Files read
- crates/vr-ide/src/commands/file.rs — read: the diff; 40-60, 128-200, 285-360, 495-515, 570-600, 655-680, 750-800, 875-960 (`save_doc`, its callers, `injected_commit_error`, `seam`)
- crates/vr-ide/src/dialog_tests.rs — read: 530-830, 1230-1265
- crates/vr-core/src/document.rs — read: 526-534, 705-745, 1780-1830 (the contract the seam sits before, and the swap-window tests)
- grep of every `save_doc` and `on_next_commit` / `fail_next_commit` caller in crates/
- $TEAM_WS/04_dev_GF-SAVEOWN.md, review_GF-SAVERACE.md, decisions.md (D-CI-1); qa-artifacts/GF-SAVEOWN: check.log, build.log, green.log, mutation.log, mutation-held.log; `cmp` of file.rs.fixed and dialog_tests.rs.fixed against the commit

## Rule check GF-SAVEOWN
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | `show --stat`: only dialog_tests.rs and file.rs; the file.rs change is a cfg(test) block plus a doc comment |
| BASE-2 | pass | no contract touched; release `save_doc` unchanged |
| BASE-6 | pass | added comments are English, explain a trap (what held runs prove, why they do not replace `Before`), with no history wording; `on_next_commit` doc matches its 4 call sites |
| BASE-7 | pass | 56542018: author mvanvu, imperative English subject, no trailer or attribution |
| BASE-8 | pass | no manifest or lockfile change |
| BASE-9 | pass | no input boundary; test seam only |
| BASE-12 | pass | worktree of this repo only |
| BASE-16 | pass | reuses `seam::before_commit`, `Place::Held` and the `held` flag; no new API |
| BASE-20, 22, 26, 27, 28, 30, 33, 36, 39, 44, 47, 53, 55 | pass | n-a: test code plus a cfg(test) hook; no removal, new names, rewrite, shared data, schema, UI flow or shown value |
| BASE-21 | pass | logs hold no secrets |
| BASE-23 | pass | all four Enter commit paths (save_as_doc, Replace, Keep mine, own-path Save) now have held runs; green.log shows `held 8` for all 7 mode lines |
| BASE-25 | n-o | guard and clippy deferred to the batch gate (project batch rule, USER-20) |
| BASE-32 | pass | D-CI-1 (GF-SAVEOWN joins the batch) done as stated; D64 and D87 behaviour unchanged |
| BASE-35 / USER-20 | pass | one check, a sequential green run and one mutant via run-heavy (logs); no cargo run by the reviewer |
| BASE-35 / USER-21 | pass | diff, commit, notes and this file name no other project, host or account. check.log shows run-heavy's slot line naming another working dir; that is tool output in a log, not in the task's text |
| BASE-37, 45, 46, 48, 52 | pass | n-a: no running-app defect, AC or machine-state claim; green.log follows the last runtime edit (file.rs.fixed = commit; dialog_tests change after green is comment-only) |
| BASE-38 | pass | rustfmt on the two task files only (notes) |
| BASE-42 | pass | no parallelism or timeout setting changed |
| COST-* | n-o | self-attested (developer's notes) |
