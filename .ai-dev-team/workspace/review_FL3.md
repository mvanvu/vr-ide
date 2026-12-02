# Review FL3 (commit 3e43616, team/fl3)

Verdict: APPROVED

Files read: plugin_installs_tests.rs (read), plugin_installs_extra_tests.rs (read). Product code: not touched.

## Judgement
1. Root cause. The evidence supports a test-side cause. Timed probes show `obtain` taking 0.6-6.8 s and always answering. Three of three loaded runs failed before the fix, including a mutated re-run that failed with `slow 8.78s`. After the fix the same loaded runs passed. No product stall is shown. The notes also rule out the spawn lock (2 s, gives Busy) and the unconditional `send`. The remaining risk is that the baseline at default load did not fail (0/1), so the repro depends on the 48-thread load. That is acceptable for a load-class flake.
2. 30 s bound. The product bounds the first check at `FETCH_TIMEOUT` 20 s (`FIRST_WAIT` in `team_start.rs`) and local git at `LOCAL_TIMEOUT` 30 s. The first clone now happens in `Env::new`, so the 12 clones no longer count against the bound. A real hang, such as an unbounded read of a FIFO or /dev/zero, still fails. `starts()` panics at 60 s, and the `elapsed < 30 s` assert catches anything slower than 30 s. The bound is not tight to a healthy check, which takes seconds. It does prove that no case runs into an unbounded wait.
3. Deadline-based waits. `settle`, `starts` and the switch loops all use `Instant::now() + CHECK_WAIT` with a panic on expiry. `wait_first(CHECK_WAIT)` takes an explicit timeout. There is no unbounded loop.
4. Assertions. None are weakened or removed. One is added: `Env::new` asserts the first snapshot exists. The only loosened value is the 8 s bound, which became 30 s.
5. "vr-ide code decides" rule: n-a, because only tests changed.

## Findings
- blocker: none
- major: none
- minor: the 30 s bound is equal to `LOCAL_TIMEOUT`, so it cannot catch a stall shorter than that, such as a product-bounded 20 s wait. This is acceptable for a test named "never stop the start". No change is requested.
- minor: `ai_tests::WAIT` and `wait_for` (10 s) stay as they are, and the developer's notes already hand them to FL4. Out of scope here.

## Rule check FL3
| Rule | Result |
|---|---|
| Deadline-based waits, no unbounded loop | pass |
| No assertion weakened or removed | pass (the 8 s to 30 s bound is a justified loosening) |
| Test-only change, no product code touched | pass |
| No `\|\| true` or `&& false` added | pass (per the notes; not re-run) |
| Product decides, not the model | n-a |

I did not re-run the tests. I relied on the developer's logs in qa-artifacts/FL3.
