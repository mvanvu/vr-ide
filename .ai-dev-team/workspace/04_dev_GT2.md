# GT2 vr-term tests/flood.rs ran >20 min in the debug workspace gate
- Mode: bug fix (reproduce first). Worktree /home/vu-dev/DEV/vr-ide/.worktrees/gt2, base f72360f3.
- Files changed: none (no code change is warranted — see Cause).
- Tests added: none.
- Deviations from the plan: none.
- Out-of-scope issues noticed: the gate's single 1800 s cap covers compile + all test binaries; see Recommendation.

## Progress
- Notes created; reproduced `cargo test -p vr-term --test flood` (debug, as the gate runs it) via run-heavy with `timeout 900`.
- Gate log analysis done (below).
- Verdict: neither a hang nor debug-slow; no edit to flood.rs, common/* or src.

## Cause
The flood test is not what used up the gate's time. From `$TEAM_WS/qa-artifacts/GATE-UX4/test2.log`:
- `Finished \`test\` profile [unoptimized + debuginfo] target(s) in 12m 15s` — 735 s of the 1800 s cap was compile.
- `finished in` of the binaries that ran before flood: vr-ide lib 86.6 s, a vr-ide test binary with `remote_guard_*` tests 714.1 s (four tests "running for over 60 seconds"), then 27.3 + 31.8 + 21.7 + 11.7 + 74.4 + 19.6 s and several sub-second ones ≈ 990 s.
- 735 + ~990 ≈ 1725 s, so `tests/flood.rs` had at most ~75 s when run-heavy stopped the whole `cargo test --workspace` at 1800 s. It was the binary that happened to be running at the cap, not a stuck one.

Standalone, the same debug test finishes in 13.4 s with a large margin on every oracle:
```
running 2 tests
test hundred_megabytes_of_output_strict_snapshot_budget ... ignored, strict timing: run with --release on a quiet host (QC / bench)
flood: 104857600 bytes in 13.361813543s = 7.5 MB/s; 5420 snapshots: median 256.674µs, p99 370.819µs, max 3.247754ms; RSS before 3368 kB, peak 33264 kB
test hundred_megabytes_of_output_keeps_memory_bounded_and_snapshots_responsive ... ok
test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 13.38s
```
(log: `$TEAM_WS/qa-artifacts/GT2/repro.log`; compile 9.5 s on the GT2 target dir.)
- Hang ruled out: the test has its own 300 s `flood did not finish` deadline (flood.rs `flood()`), checked after every snapshot; the reader yields to waiting snapshots (`terminal.rs` `Feed::parse`, `snapshot_waiting`), so `term.snapshot()` cannot block behind the reader; p99 0.37 ms / max 3.2 ms confirms it.
- Debug-slow ruled out: Cargo.toml already builds vr-term, alacritty_terminal and vte at opt-level 3 in the dev profile; 7.5 MB/s → 13 s.
- Guarantees kept unchanged: RSS growth < 96 MB (measured ~29 MB), p99 < 50 ms (measured 0.37 ms) in the default test; strict 5 ms / 20 ms budget stays `#[ignore]` for the release run `cargo test -p vr-term --release --test flood -- --ignored`.
- many_floods.rs: same cause does not apply (no flood.rs defect); not touched.

## Recommendation for the leader (gate, not code)
- Split the gate so compile is not charged to the test cap: `cargo test --workspace --no-run` through run-heavy first, then `cargo test --workspace --no-fail-fast` with its own cap; with a warm target the test phase measured ≈ 990 s + flood 13 s + the rest.
- The real time sink is the vr-ide binary with the `remote_guard_*` tests (714 s); that is a separate task if the leader wants the gate shorter.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| flood helpers | crates/vr-term/tests/common/mod.rs | existing `opts`, `spawn_opts`, `has_text`, `rss_kb` — no change |

## Failure cases
- pty back-pressure: n-a for a code change — flood passes in 13.4 s, reader drains 100 MB (repro.log); covered by existing tests/backpressure.rs (passed in gate log, 1.54 s).
- reader threads: n-a — reader niceness / yield-to-snapshot path observed working (p99 0.37 ms); backpressure.rs `reader_threads_run_below_the_priority_of_the_thread_that_started_them` passed in gate log.
- debug-build throughput: measured 7.5 MB/s debug (repro.log); no change needed.

## Self-review
- No file in the repo changed; `git -C /home/vu-dev/DEV/vr-ide/.worktrees/gt2 status --short` is empty.
- Only one cargo command was run (the allowed flood test, once); no other cargo test, no cargo check needed since nothing changed.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | no repo file changed; worktree status empty |
| BASE-3 | pass | reproduced first: repro.log shows flood passing in 13.38 s; gate timeline from test2.log |
| BASE-14 | pass | the cargo run went to a background task with `timeout 900`, read once on completion |
| BASE-19 | pass | notes created before the first command run; progress lines above |
| BASE-37 | pass | defect replayed with the gate's exact debug command (repro.log) |
| BASE-54 | pass | build output only in `$TEAM_WS/qa-artifacts/GT2/target` |
| COST-5 | pass | nothing left running: background task bzzwzfci1 exited 0 |
| COST-16 | pass | trimmed test output pasted under Cause |
| COST-26 | pass | only `cargo test -p vr-term --test flood`, as the leader's exception allows |
| COST-31 | pass | `## Failure cases` and `## Self-review` above |
| USER-20 "one queued cargo check per task; the batch gate runs tests" | pass | leader exception used once: `cargo test -p vr-term --test flood` with timeout 900 (repro.log); no cargo check needed, no file changed |
| COST-8 | pass | reads batched (gate-log timeline in one grep); no script wrote project files |

n-a: BASE-2, BASE-4, BASE-5, BASE-6, BASE-8, BASE-9, BASE-10, BASE-11, BASE-12, BASE-13, BASE-16, BASE-18, BASE-20, BASE-21, BASE-22, BASE-23, BASE-25, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-35, BASE-36, BASE-38, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-52, BASE-53, BASE-55, BASE-56 (no code, test, contract, dependency or UI change in this task — diagnosis only)
n-a: BASE-7, BASE-24 (no git staging or commit; nothing to commit) · BASE-15 (no process stopped) · BASE-17 (no install) · BASE-34 (no step denied) · BASE-51 (no mutation or debug line; no file copied or changed)
n-a: COST-1, COST-2, COST-3, COST-4, COST-6, COST-7, COST-9, COST-10, COST-11, COST-12, COST-13, COST-14, COST-15, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-39, COST-40 (single excepted test run, no build of changed code, no audit, no UI, no related set since no file changed)

## Files
- none
