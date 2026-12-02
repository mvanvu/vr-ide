# FR-17 Explorer place jobs need keys
Worktree: .claude/worktrees/fr17 (branch fr17-task). Side: fe.

## Progress
- read: review_R23 fix round 1 re-check, 04_dev_R23 notes
- red tests written: 7 (remote_file_tests.rs); originals copied to qa-artifacts/FR-17/
- red run: 6 failed / 1 passed (folder delete passed by race: save landed before delete; its pending==2 assertion is not order-proof). Failures: queued notice missing (delete, rename), a.txt recreated (rename-then-save, move), two tabs on x.txt (Save As x2).
- code: place_jobs run_paths + folder-aware shares + start_save path refresh + conflict_path; explorer 5 call sites -> run_paths; kept_changed en/vi text
- rustfmt on 3 changed .rs; red proofs M1/M2 in qa-artifacts/FR-17/mutate.log, restored+cmp; related remote_file explorer -> 153 passed. Next: whole vr-ide via run-heavy (background)
- whole vr-ide via run-heavy: lib 1459 passed, 0 failed, 7 ignored; integration 3+4+7+4 passed. Next: guard
- guard (as written, last): `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> fmt silent, clippy "Finished `dev` profile ... in 2m 00s", exit=0.

## Summary
- Files changed (worktree .claude/worktrees/fr17):
  - crates/vr-ide/src/place_jobs.rs: `run_paths` (keyed run for explorer jobs; queued behind earlier jobs on its paths with `defer`, its late answer always `When::Late`); `PlaceJob::shares` folder-aware (a key matches the same path, any path below it, or a folder above it); `start_save` re-reads the tab's path for a plain save (`How::Checked`, own == target) when it starts; Save As keeps an edited other tab under a free `stem (conflict).ext` name (`conflict_path`), InSync, rewatched.
  - crates/vr-ide/src/commands/explorer.rs: new entry `[path]`, rename `[from, to]`, paste/copy `sources + dest`, move `each from + dest/name`, delete `checked` -> `place_jobs::run_paths` (was `run`, no keys).
  - crates/vr-ide/src/i18n/{en,vi}.toml: `rfile.kept_changed` text only (the tab stays under the new name; list entries are "x.txt → x (conflict).txt").
  - crates/vr-ide/src/remote_file_tests.rs: 6 new tests + 1 changed (below).
- Tests (RemoteFs over testkit, link cut = slow link):
  - remote_file_save_then_delete_on_a_slow_link_keeps_the_delete
  - remote_file_save_then_folder_delete_on_a_slow_link_keeps_the_delete
  - remote_file_save_then_rename_on_a_slow_link_leaves_only_the_new_name
  - remote_file_rename_then_save_on_a_slow_link_saves_the_new_name
  - remote_file_save_then_move_or_copy_on_a_slow_link_carries_the_saved_text
  - remote_file_late_save_as_kept_tab_takes_a_free_conflict_name
  - changed: remote_file_late_save_as_keeps_another_tab_on_the_target_typed_into_meanwhile (now: one tab on x.txt, the edited one at "x (conflict).txt", saving it writes only that new file, no watch warning)

## Design choices
1. Keys: the explorer job's keys are the affected paths (and the paths it creates). Tabs under them and file jobs under a folder are covered by the folder-aware match in `shares` rather than listing every tab path: it also covers a file job with no tab yet (an open running under a folder being deleted) and costs no scan of the tabs. Every existing file key is a file path, so for file-only jobs the match is unchanged (no two distinct file paths are prefixes of each other).
2. Late Save As: chose the "(conflict)" rename. Reason: RemoteFs keeps one server version per path, so two tabs on one path share it; the watch, `find` and the recheck reach only the first tab, and after one tab writes, the other's save would expect the new version and write over it silently. Moving the edited tab to a free name removes the shared state entirely; its first save expects the file absent (RemoteFs knows no version for that name), so an existing server file of that name asks before anything is replaced. Covering both tabs in the watch/recheck would still leave the shared version token, and touch app.rs too.
3. Rename then save: a save queued behind a rename starts on the tab's new path (start_save re-reads it), never the old one.
4. R23 round-1 protections kept: finish_save Close keeps edited tabs, finish_trash keeps tabs typed into after the snapshot (remote_file_late_delete_keeps_a_tab_typed_into_meanwhile and the other late_* tests pass unchanged).

## Red proofs (qa-artifacts/FR-17/)
- Before the code: 6 of 7 new/changed tests failed (queued notice missing; a.txt recreated after rename-then-save; a.txt left after move; two tabs on x.txt). The folder-delete test passed by race before its "queued" assertion was added.
- M1 `shares` back to exact match -> remote_file_save_then_folder_delete_on_a_slow_link_keeps_the_delete FAILED; restored: `cp qa-artifacts/FR-17/green/place_jobs.rs crates/vr-ide/src/place_jobs.rs && cmp` -> identical.
- M2 no path refresh in start_save -> remote_file_rename_then_save_on_a_slow_link_saves_the_new_name FAILED; restored with cp, `cmp` -> identical. Log: qa-artifacts/FR-17/mutate.log.
- Pre-task copies of the 5 files are in qa-artifacts/FR-17/ (not restored: they are the baseline, the task's edits are intended).

## Commands (trimmed)
- `cargo test -p vr-ide --lib -- remote_file explorer` -> test result: ok. 153 passed; 0 failed; 0 ignored; 1313 filtered out
- `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide` -> lib: ok. 1459 passed; 0 failed; 7 ignored; integration: 3, 4, 7, 4 passed; 0 failed
- guard: `cargo fmt --all --check` (no output) `&& cargo clippy --workspace --all-targets -- -D warnings` -> Finished, exit=0
- `rustfmt --edition 2024` on place_jobs.rs, commands/explorer.rs, remote_file_tests.rs only.

## Deviations
- i18n en/vi `rfile.kept_changed` text changed (4th file area): the old text said "saving asks first", which no longer describes the outcome. No new key.
- `place_jobs::run` (unkeyed) now has no caller; kept as the general entry of the module (its docs and the plan's `run_place_job`). Removal is the leader's call.

## Out-of-scope issues noticed
- vr-remote `RemoteFs::rename`/`move_to` do not carry the server version known for the old path (and the paths under a folder) to the new one, so the first save of a tab after any remote rename or move asks "File Changed on Disk" although nobody else changed it (safe, never overwrites, but a false question). remote_file_rename_then_save_on_a_slow_link_saves_the_new_name asserts the current safe behaviour (asks, Keep mine writes b.txt). Fix belongs in crates/vr-remote/src/fs.rs (move DocMeta entries on a successful rename).

## New states
| State | quit | cancel/Esc | error halfway | input changes | second request | concurrent writer | never returns |
|---|---|---|---|---|---|---|---|
| explorer job queued (`run_paths` defer) | quit save-all unaffected (only saves gate quit); queue dropped with the window | nothing to cancel; the confirm was already answered | earlier job's worker died -> dropped with `rfile.stopped`, the queued one then starts; its own error -> notice (When::Late) | it starts with the paths checked at ask time; tabs it moves are found by path then (`retarget`), saves re-read the tab path | FIFO behind it (test rename_then_save) | server-side: its own error notice, as before | a hung earlier job holds only that path's queue; workspace switch clears it (`PlaceJobs::clear`) |
| kept tab under "(conflict)" | normal modified tab (quit asks) | n/a | first save: file of that name exists -> conflict question, nothing replaced | normal | normal | a server file of that name appearing -> first save asks | n/a |

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| ordering of explorer jobs | place_jobs.rs `blocked`/`defer`/`run_on`/`drain` | reused; only `run_paths` wrapper added |
| free name | explorer.rs `copy_name` (server-checked copy names, needs fs) | not fit (it probes the server); small `conflict_path` checks open tabs only, the save checks the server |
| notice for kept tab | i18n `rfile.kept_changed` | reused key, text updated |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| SEC-R14 | pass | no save replaces a server version the user did not see: explorer jobs ordered with file jobs (5 save/rename/delete/move tests), kept Save As tab saves expecting absent (late_save_as tests), rename-then-save asks before writing b.txt |
| BASE-1 | pass | diff: place_jobs.rs, commands/explorer.rs, remote_file_tests.rs, i18n en/vi kept_changed text (deviation listed) |
| BASE-2 | pass | no contract change; RemoteFs API untouched |
| BASE-3 | pass | 7 tests seen red before code; M1/M2 mutation reds in qa-artifacts/FR-17/mutate.log |
| BASE-4 | pass | "Commands (trimmed)" above |
| BASE-5 | pass | whole vr-ide through run-heavy.sh; related filter run directly as the brief lists |
| BASE-6 | pass | English code and comments; comments say why, no bug history |
| BASE-9 | pass | paths are checked by existing explorer checks before keys are built; no new input path |
| BASE-10 | pass | related filter `remote_file explorer` + one whole-package run as the brief asked |
| BASE-11 | pass | no stash/checkout/reset; mutations undone by cp |
| BASE-14 | pass | long runs as background tasks, turn ended; no sleep loops |
| BASE-15 | pass | no processes stopped; all background tasks ended on their own |
| BASE-16 | pass | Reuse table |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created first, progress lines per step |
| BASE-20 | pass | nothing removed (`run` kept, noted) |
| BASE-22 | pass | test names follow `remote_file_*` |
| BASE-23 | pass | rename via `rename_in` (F2, menu, /rename share it), move via `answer_move` and paste-cut share `move_and_finish`, copy via explorer.paste, delete via `answer_trash` |
| BASE-24 | pass | no git add/commit |
| BASE-25 | pass | guard as written, run last, exit 0 |
| BASE-38 | pass | rustfmt on the 3 changed .rs files only |
| BASE-51 | pass | cp qa-artifacts/FR-17/green/place_jobs.rs back + cmp identical, twice (M1, M2) |
| COST-1 | pass | whole package via run-heavy |
| COST-2 | pass | developer tests only |
| COST-3 | pass | no polling |
| COST-4 | pass | one whole vr-ide run, asked by the brief; no workspace-wide test run |
| COST-8 | pass | edits batched; no python heredoc edits |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set: remote_file (place_jobs, i18n texts) + explorer filter; integration tests in the whole run |
| COST-13 | pass | artifacts in $TEAM_WS/qa-artifacts/FR-17 only |
| COST-16 | pass | outputs grepped/trimmed |

n-a: BASE-7 (no commit) · BASE-8 (no dependency) · BASE-12 (no other repo) · BASE-13 (no untracked deletions) · BASE-21 (no secrets in output) · BASE-26, BASE-28, BASE-31, BASE-39, BASE-42, BASE-44 (no rewrite, third-party code, containers, schema, runner settings or fake adapter) · BASE-27, BASE-30 (no shared data written) · BASE-29, BASE-40, BASE-41, BASE-43, BASE-48 (no outside system or access rule) · BASE-32 (no Decisions line in the brief beyond R23's; D93 kept: explorer ops still off the UI thread) · BASE-33 (no other system state) · BASE-34 (nothing blocked) · BASE-35 (no USER rule on this area) · BASE-36 (single app) · BASE-37 (found in review, not on the running app) · BASE-45 (no AC-n in the brief) · BASE-46 (no runtime walk; tests on final code) · BASE-47 (no computed value shown) · BASE-49 (no installed program usage probed) · BASE-50 (developer, not verifier) · COST-5, COST-6, COST-7, COST-11 (no browser, audit, API probe or e2e) · COST-12, COST-14, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23 (leader/qc/CI/golden/long-run rules not exercised) · COST-15 (no goldens or snapshots regenerated)
