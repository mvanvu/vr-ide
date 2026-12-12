# GF-SAVERACE B4 gate red: save_as_new race test sweep never hit the Enter window under load
- Worktree: /home/rainy/vr-ide/.worktrees/saverace (branch team/saverace, base master 277087f6). Uncommitted, as
  the leader asked (an earlier `git add` was denied by the BASE-24 guard; nothing staged).
- Files changed:
  - crates/vr-ide/src/dialog_tests.rs — `race_enter` / `race_enter_on`: new `held` flag, `Place::Held(n)` runs,
    median step calibration, the four callers.
  - crates/vr-ide/src/commands/file.rs — test seam only: `seam::on_next_commit(f)` / `seam::before_commit()`
    in the `#[cfg(test)] mod seam`, called from the `#[cfg(test)]` block of `injected_commit_error()`.
- Tests added: no new test fn; held runs inside `race_enter_on`, used by
  `save_as_new_name_never_loses_a_concurrent_create`, `replace_never_loses_a_concurrent_write`,
  `keep_mine_never_loses_a_concurrent_write`. `save_as_to_own_path_never_loses_a_concurrent_write` passes
  `held = false` (its Enter goes through `save_doc`, which has no commit seam) and behaves as before.
- Deviations from the plan: a cfg(test) seam in commands/file.rs (the brief allowed "a test-only hook in the save
  path"). Why: no placement that is not synchronised with Enter can put a writer version inside a short, non-blocking
  Enter when no core is free. Only a barrier inside Enter can, and vr-core's `document::hook` is `#[cfg(test)]` of
  vr-core, so it is not compiled into vr-ide's tests.
- Out-of-scope issues noticed: `save_as_to_own_path_never_loses_a_concurrent_write` keeps coverage from the sweep
  only (same latent load sensitivity; it passed the B4 gate). Covering it would need the same `seam::before_commit()`
  call in `save_doc` before `doc.save()`. That is for the leader to decide.

## Why the commands/file.rs change is test-only
- `mod seam` is `#[cfg(test)]` (as before); the new thread-local, `on_next_commit` and `before_commit` live inside it.
- `injected_commit_error()` changed only inside its existing `#[cfg(test)]` block (now a block holding
  `seam::before_commit()` plus the old `commit_error` check). Without `cfg(test)` its body is still `None`, so
  release and non-test builds compile exactly the code they compiled before.
- The hook runs on the test thread inside `handle_key`, at the point `injected_commit_error()` is already evaluated:
  `save_as_doc` (Save As to a new name, Replace) and `keep_mine`, after the version to replace was taken and before
  `save_as_seen_local` / `save_overwrite_seen`. It touches no App state.

## Root cause
- The test dir is a `tempfile::tempdir()` under /tmp, which is tmpfs here (`findmnt -T /tmp` → tmpfs):
  `sync_all` returns at once, so Enter on a new name (stat, create temp, write, link-no-replace) is a short,
  CPU-only call that never blocks.
- The writer is another thread, started before Enter with an open-loop delay (`start_after(offset)` from
  `started`), before a 1 ms `sleep(lead)`. In a full workspace run every core is busy. The writer waits in a run
  queue while the main thread runs its short Enter to the end on another core, so no version begins inside Enter.
  Each run is either refused (the writer was first) or ok (the writer was after). Gate: ok=180 refused=20, raced=0.
- Secondary: the step of sweeps 2..5 was `2 * slowest / STEPS`, where `slowest` is the maximum start-to-Enter-end
  time. One stalled run made every later step coarse and pushed later placements past Enter.

## Fix
- `Place::Held(n)`: before Enter the run registers `seam::on_next_commit`. When Enter reaches the commit, the hook
  starts a RacingWriter of `n` versions and blocks until the first version is in place
  (`wait_for_versions(1, 30 s)`, which panics on timeout). Then Enter goes on and commits.
- `HELD_RUNS = 8` per writer mode, after the sweep. They alternate n = 1 (nothing else changes the file before the
  commit, so a save that replaces the held version always fails the test) and n = 6 (the later versions race the
  commit itself).
- Each held run asserts that the seam was reached ("Enter never reached the commit seam"), that the save was refused
  (`!ok`), and that the version began between `enter_at` and the end of Enter. It also goes through every check a
  sweep run gets: `assert_exchange_proofs_known`, `assert_no_lost_write_swapping`, asks-again / told-of-copy.
- Sweep step for sweeps 2..5: the median of the sweep runs' start-to-Enter-end times, not the maximum. The sweep's
  early-stop condition is unchanged and counts sweep runs only, so the unsynchronised sweep explores as much as before.
- The summary line prints `raced=N (sweep S, held H)`, so a gate log shows whether unsynchronised writers still hit Enter.

## Oracle argument (assertion changes, for the opus reviewer)
Nothing was removed or relaxed. The coverage assertion `raced > 0` keeps its condition and message. The safety
checks still run on every run, and the Before/After fallbacks are unchanged. What changed:
- `raced` now also counts held runs.
- Held runs add three assertions of their own.
- No longer guaranteed by the coverage assertion alone: that an *unsynchronised* writer began inside Enter on that
  machine. That is exactly what cannot be had under load (see root cause). Asserting it makes the test flaky
  without catching any extra defect, and its count stays visible as `sweep S`.

Each defect class the test exists for, and what catches it now:
1. **Lost create.** A file created after the name was taken (the version taken at submit) is replaced by the save.
   - Held runs create that file inside Enter, before the commit, in every run whatever the load.
   - The n = 1 runs make detection deterministic. A save that ignores the submit version succeeds (fails `!ok`) and
     leaves ours over a version that began before Enter ended (fails `assert_no_lost_write_swapping`).
   - Proven by mutation (`save_as_doc` → `save_as_local`, which ignores `seen`):
     - with only n = 6 held runs, save_as_new failed 2/4 and replace 4/4 (mutation.log);
     - with the alternating n = 1 / 6 runs, save_as_new failed 8/8 (mutation2.log).
   - The narrower sub-window inside vr-core `write_atomic` (after `still_fresh`, before `create_if_absent`) is pinned
     by vr-core `document::tests::save_as_seen_never_replaces_a_file_created_after_it_was_seen_absent` (hooks at
     BeforeRename and BeforeSwap). The n = 6 runs and the sweep still race it with real concurrency.
2. **A refusal that does not tell the user.** `asks_again || told_of_copy` is checked on every refused run. Held
   runs guarantee at least 8 refused runs per mode through the real "created meanwhile" / "changed" paths.
3. **A torn or mixed file, or `ours` left after a refusal.** `assert_no_lost_write_swapping` on every run, unchanged.
4. **A test that silently stops racing** (why the coverage assertion exists). Each held run asserts the seam was
   reached and the version began inside Enter, so if the seam moved out of Enter or stopped firing, the held runs
   fail instead of passing vacuously.

## Commands run + result (trimmed)
All through `$TEAM_BIN/run-heavy.sh`, target dir `$TEAM_WS/qa-artifacts/GF-SAVERACE/target`, `CARGO_PROFILE_DEV_DEBUG=0`.
- `rustfmt --edition 2024 --check crates/vr-ide/src/dialog_tests.rs crates/vr-ide/src/commands/file.rs` → ok
  (one reflow applied earlier to my own file only).
- `cargo check -p vr-ide --all-targets` (final code) → exit 0, no warnings, `Finished dev profile ... in 16m 22s` (check.log).
- Red, original code (gate red not reproduced locally; the B4 gate log remains the red):
  - `load-run.sh 4 32 dialog_tests::save_as_new_name_never_loses` (red.log): idle raced=4,3,3,2; with 32 burners
    raced=1,4,3,3. Passes.
  - `TT=32 load-run.sh 4 64 dialog_tests` (red2.log): with 64 burners save_as_new raced=1,2,1,1; one run needed 3
    sweeps (ok=102 refused=18). The margin falls toward the gate's 0.
  - `taskset -c 0` alone: raced=1,2,2. `pinned-run.sh` with 4 burners on the same CPU (red3.log): raced=38,12,27.
    Time-slicing preempts Enter and so widens the window, unlike the gate's many busy cores.
- Mutation red (copy file.rs.fixed; undone with `cp`, `cmp` → identical):
  - mutation.log (n = 6 held runs): `panicked at dialog_tests.rs:715` "saved over a version created while Enter ran"
    and `testutil.rs:349` "lost write: 1 writer version(s) were replaced by our bytes and a later writer version
    overwrote ours". save_as_new failed 2/4, replace failed 4/4.
  - mutation2.log (final held design): save_as_new `test result: FAILED` 8/8 (testutil.rs:349 / :359).
- Green, final code: `TT=32 load-run.sh 4 64 dialog_tests` (green2.log):
  - `test result: ok. 27 passed; 0 failed` in 8/8 runs (4 idle, 4 beside 64 burners);
  - all 40 held mode lines (5 per run × 8) show `held 8`;
  - save_as_new idle raced=14,10,11,11; under burners raced=10,13,11,14.
  - (green.log: the same run on the pre-`Held(n)` version, also 8/8 green.)
- Scripts: qa-artifacts/GF-SAVERACE/load-run.sh `<runs> <burners≤64> <filter>...` (env `TT` = test threads) and
  pinned-run.sh. Burners only run inside these scripts, stopped by their trap.

## Tests for the gate
- `dialog_tests::save_as_new_name_never_loses_a_concurrent_create` — the B4 red. In the full workspace run under
  load its line must show `held 8`; held runs give coverage whatever the load.
- `dialog_tests::replace_never_loses_a_concurrent_write` and `dialog_tests::keep_mine_never_loses_a_concurrent_write`
  (InPlace and TempRename) now also run held runs. They show that a version written after the shown version and
  before the commit is refused and the user is asked again.
- `dialog_tests::save_as_to_own_path_never_loses_a_concurrent_write` — unchanged behaviour (`held = false`).
- The `seam::fail_next_commit` tests in dialog_tests.rs (~line 1225+) — `injected_commit_error`'s test block
  changed; they show the injected error still reaches the user (green in green2.log: all 27 dialog tests).
- Not run here: clippy and the profile guard. USER-20 allows only the one check plus the single test, and the
  profile is in the state folder, which I may not read. Both are left to the batch gate.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| a hook inside Enter from vr-ide tests | vr-core `document::hook` (`#[cfg(test)]` of vr-core: not compiled for vr-ide tests), vr-ide `commands::file::seam` | extended vr-ide `seam` (same thread-local pattern as `fail_next_commit`), fired from the existing `injected_commit_error` commit point |
| a writer that waits for its first version | vr-core testutil `RacingWriter::start` + `wait_for_versions` | reused, unchanged |

## Failure cases
- A timing-calibrated sweep misses the Enter window under parallel load → test
  dialog_tests.rs::save_as_new_name_never_loses_a_concurrent_create (held runs; green2.log under 64 burners).
- The slowest-run calibration is skewed by one outlier → dialog_tests.rs `race_enter_on` median step. No separate
  test: it is a calibration, not an outcome, and coverage no longer depends on it.
- Another writer between the check and the write (created after the name was taken, before the commit) → held runs
  in save_as_new / replace / keep_mine (`assert!(!ok)` and the oracle). Mutation-proven: mutation2.log 8/8 red.
- A crash halfway (temp + rename) → n-a: no write path changes; vr-core `write_atomic` is unchanged.
- A hook left unfired, leaking into a later run on the same thread → a held run whose seam does not fire fails at
  once ("Enter never reached the commit seam"). The hook is taken out of the thread-local before it runs.

## Self-review
- Release build: the seam and the `before_commit()` call are inside `#[cfg(test)]`; non-test
  `injected_commit_error` is unchanged (`None`).
- The hook runs while `app.docs[i]` is mutably borrowed. It captures only a path clone, the mode and an `Rc` slot,
  so there is no borrow conflict.
- Keep mine and Replace reach `injected_commit_error` after their `seen` checks. The held version is written after
  `seen`, so `still_fresh` refuses. InPlace versions differ in length from SHOWN, so the stamp changes.
- `spans` is filled only by sweep runs, and holds 40 entries at the first recalibration.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat` → crates/vr-ide/src/dialog_tests.rs, crates/vr-ide/src/commands/file.rs (cfg(test) seam only); crates/vr-ide/src/cleanup/ untouched |
| BASE-3 | pass | gate red (raced=0) on the original code; mutation red: mutation2.log save_as_new FAILED 8/8; green2.log 8/8 |
| BASE-4 | pass | `## Commands run + result`: check.log exit 0 no warnings; green2.log "27 passed; 0 failed" × 8; rustfmt --check ok |
| BASE-5 | pass | every cargo/test run via `$TEAM_BIN/run-heavy.sh`; no process left (burner scripts trap-stopped, runs exited 0) |
| BASE-6 | pass | English; comments only on traps (hook taken out before it runs; why held runs exist; n = 1 vs 6; median vs outlier) |
| BASE-14 | pass | long runs were background tasks, waited for by notification |
| BASE-16 | pass | `## Reuse` table |
| BASE-19 | pass | notes created before the first edit; progress logged per step (also used to resume after the network drop) |
| BASE-32 | pass | no decision touched (brief: none recorded); D87/D89 behaviour unchanged |
| BASE-34 | pass | BLOCKED-STEPs recorded: missing toolchain (since fixed by the leader), `git add` denied by the guard (leader commits) |
| BASE-38 | pass | rustfmt only on crates/vr-ide/src/dialog_tests.rs and crates/vr-ide/src/commands/file.rs |
| BASE-51 | pass | originals/fixed copies in qa-artifacts/GF-SAVERACE/*.orig, *.fixed; red swap and mutation undone with `cp`; `cmp` → identical |
| BASE-54 | pass | builds, logs and scripts only in $TEAM_WS/qa-artifacts/GF-SAVERACE/ |
| COST-1 | pass | heavy commands via run-heavy.sh |
| COST-5 | pass | burners stopped by the scripts' traps; all background tasks exited |
| COST-8 | pass | edits batched per file; runs batched (check + green in one task) |
| COST-13 | pass | load-run.sh, pinned-run.sh in qa-artifacts/GF-SAVERACE/ |
| COST-16 | pass | full outputs in red*.log, mutation*.log, green*.log, check.log, build.log; only summaries read |
| COST-25 | pass | burners ≤ 64 (32 CPU threads × 2) only inside the scripts run via run-heavy.sh, trap-stopped |
| COST-26 | pass | only the race tests / dialog_tests ran, no whole suite |
| COST-31 | pass | `## Failure cases` written before code; `## Self-review` |
| COST-37 | pass | one target dir for every build of this task (incremental rebuilds 40 s – 4 min after the cold one) |
| COST-38 | pass | `## Tests for the gate` lists every changed test and what it proves |
| USER-20 "Rust builds never run in parallel and never per task; ONE queued cargo check; the single failing test a few times via run-heavy (leader exception)" | pass | runs sequential via run-heavy; one `cargo check -p vr-ide --all-targets`; test runs limited to the race tests / dialog_tests for red, mutation and green proof |
| USER-21 "README, docs, code comments, tests, test data, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company" | pass | diff and these notes name none |

Project CLAUDE.md rule "commits author mvanvu <mvanvu@gmail.com>, no AI attribution anywhere": not exercised, as no commit
was made (the leader commits; the change is left uncommitted as asked).

n-a: BASE-2 (no contract) · BASE-7, BASE-24 (no commit; the leader commits) · BASE-8 (no dependency change) · BASE-9 (no input boundary; test-only seam) · BASE-10 (merged into COST-26) · BASE-11 (own worktree; no stash/checkout/restore) · BASE-12 (no other repository) · BASE-13 (no untracked file deleted) · BASE-15 (no process stopped by hand) · BASE-17 (nothing installed; missing toolchain reported, the leader installed it) · BASE-18 (no sub-agents) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-22 (no new config/env names) · BASE-23 (one entry per path: the Enter key handler; held runs cover the three commit paths) · BASE-25 (guard not run: the profile is in the state folder I may not read, and USER-20 limits Rust runs; the batch gate runs it) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (own code) · BASE-29, BASE-40, BASE-41 (no browser, outward write or credentials) · BASE-31 (no container) · BASE-33 (no other system) · BASE-35, BASE-52 (leader) · BASE-36 (no app scope change) · BASE-37 (not a running-app defect) · BASE-39 (no schema) · BASE-42 (no runner setting changed) · BASE-43 (no access rule) · BASE-44, BASE-55 (no UI flow) · BASE-45 (no AC) · BASE-46 (no runtime evidence of the app) · BASE-47 (no shown value) · BASE-48 (no machine state reported) · BASE-49 (no program usage probed) · BASE-50 (not a verifier) · BASE-53 (no stored value)
n-a: COST-2, COST-6, COST-7, COST-19, COST-20, COST-21, COST-24 (no UI or qc work) · COST-3 (no polling) · COST-4, COST-9 (merged into COST-26 / COST-5) · COST-10 (related set: the race tests and all dialog_tests, which hold every user of the changed seam) · COST-11 (no e2e) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader) · COST-14 (no CI wait) · COST-15, COST-17 (no goldens) · COST-18 (no full run) · COST-23 (no run over 30 min) · COST-28 (no flake rerun) · COST-30 (reviewer) · COST-39 (no leaked process)
n-a: LIFE-1, LIFE-2, LIFE-3, LIFE-4, LIFE-5, LIFE-6, LIFE-7, LIFE-8, LIFE-9, LIFE-10, LIFE-11 (no CRUD entity; the fix does not change how save-as-new overwrites or creates files — test code and a cfg(test) seam only)
