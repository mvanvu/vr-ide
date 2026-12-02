# FL3: plugin_installs "the start never answered" under load

## Root cause
Test-side, not a product stall. A start's snapshot check (`ai/team_start.rs::check` -> worker thread
`obtain` -> `PluginSource::wait_first`) runs local git: the FIRST check of each test's `Env` does a
clone of the fixture origin and an export. The product bounds that at FETCH_TIMEOUT 20 s (clone) and
LOCAL_TIMEOUT 30 s (local git). The tests waited with the shared `ai_tests::WAIT` = 10 s
(`Env::settle`, `Env::starts`, and an 8 s "slow" assert in `hostile_files_never_stop_the_start`, which
also times the clone: it builds 12 Envs, so 12 clones). Under full-lib load (many tests cloning/
spawning at once) a healthy check takes seconds.

Evidence (temporary probe `eprintln` of `obtain` and `settle` durations, removed again; full lib at
`--test-threads=48`): `obtain` took 0.6 s .. 6.8 s, routinely 2-6 s, settle up to 6.4 s, i.e. a healthy
worker uses most of the 10 s budget; the worker always answered. No lock/fd/pool defect found: the
spawn lock wait is 2 s and gives Busy (a different error), the worker thread is per-check, and the
`send` is unconditional.

## Failure rates (full lib binary, `--test-threads=48`, machine also shared with other agents)
- Before (HEAD): hostile_files failed 2/2 runs ("never answered"/slow); mutated re-run (fix reverted)
  failed 1/1 with `fifo settings: slow 8.78s`. Total 3/3 loaded runs.
- After: hostile_files and two_accounts passed 1/1 loaded runs (hostile took >60 s wall under the
  48-thread load, still passed), module 10/10 at `--test-threads=26`, one of them in 18 s wall under
  load. Default full lib twice: 2559 passed 0 failed (run 1), exit 0 (run 2).
- Default-load full lib did not fail at HEAD in my one baseline run (0/1), so the repro needs load; the
  48-thread run is the repro.

## Fix (tests only)
- `plugin_installs_tests.rs`: `CHECK_WAIT` = 60 s (just above the product's own bound), used by
  `settle`, `starts` and the switch loop; `Env::new` makes the first clone itself via
  `wait_first(CHECK_WAIT)` (asserts a snapshot) so the clone is outside what a test times; still
  deadline-based loops. `WAIT` import dropped.
- `plugin_installs_extra_tests.rs`: the "no stall" bound 8 s -> 30 s (a hang on a FIFO/dev/zero read
  is still caught; the 12 clones no longer count), the switch loop uses `CHECK_WAIT`.

## Shared pieces (for FL4, not touched)
`ai_tests::WAIT` (10 s) and `ai_tests::wait_for` (ai_tests.rs:77-87, the timeout the two ai_switch
tests hit at line 84), plus `plugin_fixture::install` whose first check clones the origin on the
worker thread. The ai_switch failures show the plugin-dir ARGV line already printed and then a 10 s
wait on a later screen state: same family (a fixed 10 s `WAIT` under load), different code path
(`wait_for` on a session screen after the switch), so not widened here. Other tests that failed at
48 threads (ai_team_tests x3, ssh, explorer, watchdog, remote_*) are the same load class, unrelated
code; they did not fail at default load.

## Gates
- fmt --all --check: clean. clippy --workspace --all-targets -D warnings: clean.
- `--test remote_guard --test hook_roots --test no_vr_team`: see report.
- `git diff -U0 | grep -nE '\|\| true|&& false'`: empty.
- Mutation: files copied to qa-artifacts/FL3/*.fixed, HEAD versions run, copied back, `cmp` identical.
- Logs: /home/rainy/DEV/vr-ide/.ai-dev-team/workspace/qa-artifacts/FL3/ (loaded-after-1.log,
  loaded-mutated-1.log, full-1.log, full-2.log).

## Reuse
None built; `wait_first` and `plugin_fixture::install` reused.

## Rule compliance
Tests-only change; no product code touched. Nothing left running.
