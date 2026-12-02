# T3b-team Cleanup deadline (fix)

Worktree `.claude/worktrees/team-t3b` (branch team-t3b, from master a6888e2).

Progress:
- read team.rs cleanup_with / cleanup_at_start and tests, implementation skill
- code: scan() worker with SCAN_DEADLINE 1.5 s in cleanup_with; tests adapted (Scan boxes), new test team_cleanup_gives_up_a_hung_scan_and_frees_the_lock
- green 48/48; red proof via mutation (recv without deadline) failed at the elapsed < 5 s assert, restored, cmp identical
- guard round 1: fmt diffs in team_tests.rs -> rustfmt on the two changed files only; guard round 2 green; tests rerun green

## Change
- Files changed: `crates/vr-ide/src/ai/team.rs`, `crates/vr-ide/src/ai/team_tests.rs`.
- `team.rs`: new `SCAN_DEADLINE` (1500 ms, below `LOCK_WAIT` 2 s so a launch arriving during a hung scan still gets the lock) with a test seam `scan_deadline()`; new `pub(crate) type Scan = Box<dyn FnOnce() -> RunningDirs + Send>` and `fn scan(Scan) -> Option<RunningDirs>`: runs the provider on a detached `team-scan` thread and waits with `recv_timeout`. `cleanup_with` now takes `running: Scan`; on `None` (timeout, spawn failure, provider panic) it logs a warning and returns `Cleaned::default()` — the exclusive lock (`_lock`) drops on return and nothing is removed (SEC-T7). A late result goes into a dropped channel and is ignored. `cleanup_at_start` passes `Box::new(running_plugin_dirs)`; `cleanup(state_dir, &RunningDirs)` clones its argument into the box.
- Public contract unchanged: `ensure`, `ensure_locked`, `TeamLock`, `TeamError::Busy`, `cleanup`, `cleanup_at_start`, `running_plugin_dirs` keep their signatures (`cleanup_with` is `pub(crate)`). Only caller outside the module: `crates/vr-ide/src/main.rs:118` (`cleanup_at_start`), untouched.
- `team_tests.rs`: seam `set_scan_deadline`; helper `given(&RunningDirs) -> Scan`; existing `cleanup_with` calls use it; `team_cleanup_reads_processes_only_under_the_exclusive_lock` now sends its flock result through a channel (the provider runs on the scan thread) and asserts `WOULDBLOCK` in the test body. New test `team_cleanup_gives_up_a_hung_scan_and_frees_the_lock`: provider blocks (up to 10 s) then would report "nothing runs, complete"; deadline seam 100 ms; asserts cleanup returns < 5 s, removed nothing, OLD still there, scan still stuck, an exclusive flock succeeds at once, `ensure_with` (lock wait 30 ms) succeeds (not Busy), then releases the scan and proves its late answer removes nothing.

## New states (round 1)
- Scan worker thread: stuck forever (D state) -> cleanup returns after 1.5 s, lock released, launches proceed; the stuck thread holds no lock or fd of the team dir (the provider only reads /proc). Test: the new test.
- Provider panics -> sender dropped -> `recv_timeout` Disconnected -> pass skipped, nothing removed.
- Thread spawn fails -> `None` -> pass skipped.
- Second cleanup while the first scan thread is still stuck: the lock is free, a new pass may run its own scan; at most one leaked thread per stuck pass (cleanup runs once per vr-ide start).
- Quit while stuck: detached thread, does not block process exit.

## Commands (trimmed real output)
Red proof (mutation `rx.recv_timeout(scan_deadline()).ok()` -> `rx.recv().ok()`), `cargo test -p vr-ide --lib team_cleanup_gives_up_a_hung_scan`:
```
panicked at crates/vr-ide/src/ai/team_tests.rs:1224:5:
assertion failed: started.elapsed() < std::time::Duration::from_secs(5)
test result: FAILED. 0 passed; 1 failed; ... finished in 10.09s
```
BASE-51: `cp $TEAM_WS/qa-artifacts/T3b-team/team.rs.orig crates/vr-ide/src/ai/team.rs && cmp crates/vr-ide/src/ai/team.rs $TEAM_WS/qa-artifacts/T3b-team/team.rs.orig` -> `cmp identical`.

Green, `cargo test -p vr-ide --lib team` (final code, log `qa-artifacts/T3b-team/green2.log`):
```
test ai::team::tests::team_cleanup_gives_up_a_hung_scan_and_frees_the_lock ... ok
test result: ok. 48 passed; 0 failed; 0 ignored; 0 measured; 1587 filtered out; finished in 1.05s
```
Guard, `$TEAM_BIN/run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'` (log `qa-artifacts/T3b-team/guard.log`):
- `cargo fmt --all --check` — passed (round 1 had diffs in team_tests.rs; fixed with `rustfmt --edition 2024` on the two changed files only)
- `cargo clippy --workspace --all-targets -- -D warnings` — `Finished dev profile ... in 1m 39s`, rc=0

- Deviations from the plan: none.
- Out-of-scope issues noticed: none.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| deadline test seam | `team_tests.rs` seam module | extended the existing thread-local seam pattern (`lock_wait`) with `scan_deadline` |
| lock probe in test | `team_tests.rs` `lock_fd` | reused |
| timeout primitive | std | `std::sync::mpsc::sync_channel` + `recv_timeout`, no new dependency |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: only team.rs, team_tests.rs |
| BASE-2 | pass | ensure_locked / TeamLock / Busy / cleanup / cleanup_at_start signatures unchanged; only `pub(crate) cleanup_with` param type changed |
| BASE-3 | pass | red proof above (mutation, 10.09 s, elapsed assert) then green |
| BASE-4 | pass | trimmed test + guard output above |
| BASE-5 | pass | guard through run-heavy.sh; the team test run is one small related filter run directly |
| BASE-6 | pass | English, comments explain why (D-state cmdline read) |
| BASE-9 | pass | SEC-T7 kept: partial scan removes nothing |
| BASE-10 | pass | only `cargo test -p vr-ide --lib team` + guard |
| BASE-11 | pass | no stash/checkout/restore; mutation undone with cp |
| BASE-14 | pass | long runs as background tasks, turn ended, no polling |
| BASE-15 | pass | only own background tasks, all completed |
| BASE-16 | pass | Reuse table |
| BASE-17 | pass | nothing installed; nothing written to $TEAM_TOOLS |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created before the first edit, progress lines above |
| BASE-23 | pass | both entry paths go through cleanup_with -> scan (cleanup_at_start and cleanup) |
| BASE-24 | pass | no git add/commit |
| BASE-25 | pass | guard exactly as written, quoted above, rc=0 |
| BASE-38 | pass | rustfmt run only on the two changed files |
| BASE-51 | pass | copy in qa-artifacts/T3b-team/team.rs.orig, cp back, cmp identical |
| BASE-54 | pass | scratch/logs only in $TEAM_WS/qa-artifacts/T3b-team/; build in the worktree's own target |
| COST-1 | pass | guard via run-heavy.sh |
| COST-3 | pass | no sleep/pgrep loops (test uses channels) |
| COST-4 | pass | no full suite |
| COST-8 | pass | edits via Edit tool, batched |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set: team_tests.rs (only test file of team.rs); main.rs caller unchanged contract |
| COST-13 | pass | scripts/logs under qa-artifacts/T3b-team |
| COST-16 | pass | test/guard output in logs, grep-trimmed |
| SEC-T7 | pass | `team_cleanup_gives_up_a_hung_scan_and_frees_the_lock`: removed empty, OLD kept, also after the late answer |

n-a: BASE-7 (no commit) · BASE-8 (no dependency) · BASE-12, BASE-13 (nothing outside the worktree/workspace, no untracked deletions) · BASE-20 (nothing removed) · BASE-21 (no secrets) · BASE-22 (new names follow neighbours: SCAN_DEADLINE beside LOCK_WAIT) · BASE-26..BASE-37, BASE-39..BASE-50, BASE-52, BASE-53 (no rewrite, shared data, browser, containers, schema, outward writes, UI, runtime repro, verifier role) · COST-2, COST-5, COST-6, COST-7, COST-11, COST-12, COST-14, COST-15, COST-17..COST-22 (no UI/browser/e2e/audit/CI/goldens/qc/leader duties)
