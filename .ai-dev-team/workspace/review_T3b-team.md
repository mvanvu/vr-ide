# Review T3b-team: cleanup scan deadline

Diff: `git -C .claude/worktrees/team-t3b show HEAD` (03f65fb). Targeted run: `cargo test -p vr-ide --lib team` gave 48 passed, 0 failed (1.07 s).

## Files read
- `crates/vr-ide/src/ai/team.rs`: read (diff, plus `cleanup_at_start`, `cleanup`, `cleanup_with`, `TeamLock::exclusive`, `lock_wait`, `plugin_dirs_in`)
- `crates/vr-ide/src/ai/team_tests.rs`: read (seam, `given`, adapted tests, new hung-scan test)
- `crates/vr-ide/src/main.rs:118`: read (only caller, `cleanup_at_start`, unchanged)

## Checks
- **Lock released on every exit path.** `_lock` is a local in `cleanup_with`, so it drops on every return. Timeout: `recv_timeout` returns `Err(Timeout)`, then `None`, then return. Panic in the provider: unwinding drops `tx`, so `recv_timeout` returns `Disconnected` at once. The workspace sets no `panic = "abort"`. Spawn failure: `.ok()?` returns `None`, and the closure, with the box in it, is dropped. Each case leads to `return done` with nothing removed.
- **Nothing deleted on a partial or late scan.** The pass stops before `list()` on `None`. The late thread can only `send` into a channel whose receiver is gone. That send fails silently, and the provider (`running_plugin_dirs`, reading `/proc` only) holds no team fd or lock. The test proves that OLD survives both the timeout and the late "nothing runs, complete" answer.
- **No pile-up.** `cleanup_at_start` has one caller (main.rs:118), run once per process start, and `cleanup` has no non-test caller. A stuck pass leaks at most one detached thread. That thread does not block `main` from returning (a D-state thread delays process teardown, but the detached `team-cleanup` thread already did that before T3b).
- **SCAN_DEADLINE < LOCK_WAIT.** Once cleanup holds the lock, the only bounded wait before release is the scan (1.5 s). On timeout it returns at once, so a launch that started waiting the moment cleanup took the lock still gets it with about 0.5 s to spare. When the scan succeeds, the removal phase adds a few ms of fd-based unlinks, which is unchanged from T3. A legitimately slow scan (>1.5 s) skips the pass, which is the safe direction: old dirs wait for the next start.
- **Contract for T4a unchanged.** `ensure`, `ensure_locked`, `TeamLock`, `TeamError::Busy`, `cleanup(&Path, &RunningDirs)` and `cleanup_at_start` keep their signatures. Only `pub(crate) cleanup_with` changed its parameter type.
- **Test seams.** `scan_deadline()` reads the seam under `#[cfg(test)]` only, so release builds always use the const. The seam is thread-local and read on the thread that calls `cleanup_with`, which is the test thread in the new test, so other tests running in parallel are unaffected.
- **Is the test enough?** Yes. The injected provider blocks on a channel. The test asserts that the call returns within the bound, that nothing is removed, that the scan is still stuck while an exclusive flock and a launch (`ensure_with` with a 30 ms wait) both succeed, and that the late answer changes nothing. The notes carry a red proof (a mutation to `recv()` failed the elapsed assert after 10.09 s). The adapted exclusive-lock test now passes its flock result back over a channel, and ordering holds because the provider sends before returning. A separate QC pass would add nothing that this test does not already cover.

## Findings
[minor] crates/vr-ide/src/ai/team_tests.rs: no test for the provider-panic path
Scenario: a scan that panics. Today this is safe (Disconnected, then `None`, then skip), but no test pins it, so a refactor that, for example, catches the panic and returns a default `RunningDirs { complete: true }` would delete in-use dirs without a red test.
Fix (optional): add a test with `Box::new(|| panic!("scan"))` that asserts `Cleaned::default()`, OLD still present, and the lock free afterwards.

## Rule check T3b
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | commit touches only team.rs, team_tests.rs |
| BASE-2 | pass | public signatures unchanged (checked against the diff and the callers by grep) |
| BASE-3 | pass | red proof by mutation in the notes; new test green in my run |
| BASE-4 | pass | trimmed test, fmt and clippy output in the notes |
| BASE-6 | pass | English; comments say why (D-state read) |
| BASE-9 | pass | the unknown-scan path is fail-closed (removes nothing) |
| BASE-16 | pass | reuses the `lock_wait` seam pattern and `lock_fd`; std mpsc, no new dependency |
| BASE-23 | pass | both entry points (`cleanup`, `cleanup_at_start`) go through `cleanup_with`, then `scan` |
| BASE-50 | pass | reviewer added or edited no file in the project tree |
| COST-3 | pass | the test syncs on channels, with no sleep loops |
| SEC-T7 | pass | `team_cleanup_gives_up_a_hung_scan_and_frees_the_lock`: removed nothing; OLD kept after the timeout and after the late answer; panic and spawn-failure paths return `None` (code read) |

APPROVED
