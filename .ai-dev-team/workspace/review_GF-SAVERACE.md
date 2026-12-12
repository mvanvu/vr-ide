# Review GF-SAVERACE — APPROVED

Diff: `git -C .worktrees/saverace show afbed9ba` (2 files). Read by hand; no cargo run (USER-20).

## Findings

[minor] crates/vr-ide/src/dialog_tests.rs:582-583 — comment says `Held(n>1)` "race the commit itself"; they never reach it
Scenario: held v1 is complete before `save_as_seen_path` / `save_overwrite_seen` run their early `still_fresh` (document.rs:560, :612), so every held run is refused before a temp file is written. Versions 2..6 race only the refusal and the re-asked prompt (`reopen_replace` → `take_version`), never `create_if_absent` / `replace_if_unchanged`. The notes repeat the claim ("n = 6 runs ... still race it").
Fix: reword to "more versions keep changing the file while the refusal and the prompt shown again read it", or drop the claim.

[minor] crates/vr-ide/src/dialog_tests.rs:725 — counting held refusals in `refused` skips the `Place::Before` fallback
Scenario: under load the writer thread is starved, so the sweep can end with `refused == 0`. Before this change, `Before` then ran (a version already in place before Enter: the `symlink_metadata` → Replace branch for save_as_new). Now the 8 held refusals hide it, so in that run no pre-Enter version is checked. Other tests probably cover that branch, so the risk is low.
Fix: base the fallback on the sweep's own refusals (`let swept_refused = refused;` before the held loop, then `if swept_refused == 0`).

## Test oracle (data-safety)
1. **Lost create** (a version created after `seen` was taken and before the commit): caught every run, under any load. Each n=1 held run creates the version inside `save_as_doc` after `take_version` (file.rs:351). A vr-ide defect (passing `None`, or calling `save_as_local`) replaces it, which fails `!ok` and `assert_no_lost_write_swapping`. Evidence caveat: mutation2.log fails at testutil:349/359 within 0.03 s, in the sweep and before any held run, so that log does not show the held runs catching it on their own. mutation.log r2 (dialog_tests.rs:715) does, and so does reading the code.
2. **Refusal not shown**: still caught. `asks_again || told_of_copy` runs on every refused run, and held runs add at least 8 refusals per mode on the ChangedOnDisk paths.
3. **Torn or mixed file**: still caught. `assert_exchange_proofs_known` and `assert_no_lost_write_swapping` run on every run, held runs included. `wait_for_versions` counts completed versions.
4. **Test silently no longer racing**: still caught for the held mechanism. "never reached the commit seam" and "began outside Enter" fail loudly if the seam stops firing or moves out of the key press, and `raced > 0` is kept.
5. **Narrow window inside `write_atomic`** (after the early `still_fresh`, before `create_if_absent` / `replace_if_unchanged`): **not caught deterministically by this test.** A mutant that turns `create_if_absent` into a plain `rename` passes every held run. At the vr-ide level only the unasserted sweep can catch it, and under the gate's load (sweep raced=0) it would pass. This window is pinned in vr-core: `save_as_seen_never_replaces_a_file_created_after_it_was_seen_absent` (document.rs:2337, hooks at BeforeRename and BeforeSwap) and `save_overwrite_seen_replaces_only_the_version_shown` (:1851, BeforeSwap/BeforeSwapBack). Before this change the vr-ide test did not guarantee this window either: `raced > 0` only showed that some version began inside Enter.
- **Given up**: the assertion that an unsynchronised writer hit Enter (now only printed as `sweep S`), and with it every gate-enforced real-concurrency pass over item 5 at the App level. I accept this: such an assertion cannot hold on a loaded tmpfs, and item 5 has deterministic coverage one layer down.

## Seam safety
- **Test-only**: `mod seam` is `#[cfg(test)]`. The new `before_commit()` call sits inside the existing `#[cfg(test)]` block of `injected_commit_error`. Without cfg(test) its body is still `None`, the same as before. No `feature` cfg was added.
- **Per-thread**: the hook lives in a `thread_local!`. It is registered and fired only on the test thread (inside `handle_key`); the writer thread never calls the seam. A test running in parallel on its own thread cannot see it. The hook is `take()`n before it runs, so it fires at most once. It stays registered only if Enter never commits, and then the test already fails at that assert. `fail_next_commit` users are unaffected (no hook means a no-op).

## Files read
- crates/vr-ide/src/commands/file.rs — read: the diff plus callers 290-305, 340-445, 455-640, 765-800, 890-960
- crates/vr-ide/src/dialog_tests.rs — read: 530-760, 1068-1130
- crates/vr-core/src/document.rs — read: 553-600, 790-848, 1139-1265, 2337-2361 (contract the seam sits before)
- crates/vr-core/src/testutil.rs — read: 60-165 (RacingWriter start/wait/stop)
- $TEAM_WS/04_dev_GF-SAVERACE.md; qa-artifacts/GF-SAVERACE/green2.log, mutation.log, mutation2.log, check.log (summaries)

## Rule check GF-SAVERACE
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | `show --stat`: only dialog_tests.rs and file.rs (cfg(test) seam) |
| BASE-2 | pass | no contract touched; release `injected_commit_error` unchanged |
| BASE-6 | pass | added comments are English with no history wording (grep of added `//` lines); one inaccurate claim filed as minor above |
| BASE-7 | pass | afbed9ba: author mvanvu, imperative English subject, no attribution, 2 task files only |
| BASE-8 | pass | no manifest or lockfile change |
| BASE-9 | pass | no input boundary; test seam only |
| BASE-12 | pass | worktree of this repo only |
| BASE-16 | pass | extends existing `seam` and reuses `RacingWriter::start` / `wait_for_versions`; notes `## Reuse` |
| BASE-20, 22, 26, 27, 28, 30, 33, 36, 39, 44, 47, 53, 55 | pass | not applicable: test code plus a cfg(test) hook; no removal, new names, rewrite, shared data, schema, UI flow or shown value |
| BASE-21 | pass | logs hold no secrets |
| BASE-23 | pass | all three commit paths that call `injected_commit_error` (save_as_doc new name, Replace, keep_mine) get held runs; save_doc has no seam (GF-SAVEOWN, D-CI-1) |
| BASE-25 | n-o | guard and clippy not run; deferred to the batch gate (project CLAUDE.md batch rule, USER-20) |
| BASE-32 | pass | D-CI-1 respected: save_as_own passes `held=false`; D87/D89 behaviour unchanged |
| BASE-35 / USER-20 | pass | one `cargo check`; runs sequential via run-heavy (notes, check.log) |
| BASE-35 / USER-21 | pass | diff, commit and notes name no other project, host or account |
| BASE-37, 45, 46, 48, 52 | pass | not applicable: no running-app defect, AC, runtime claim on a machine, or request; green2.log 06:40 follows the final edit (check.log 06:36) |
| BASE-38 | pass | rustfmt on the two task files only |
| BASE-42 | pass | no parallelism or timeout setting changed (the 30 s wait already existed in the Before runs) |
| LIFE-1..11 | pass | not applicable: no CRUD entity |
| COST-* | n-o | self-attested (developer's notes) |
