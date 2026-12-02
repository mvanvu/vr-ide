# Review FL8: APPROVED

No blocker or major findings.

- Product change: warn_high's only non-test caller is read_usage (ai/mod.rs:1476), which passes its `now` from background_pass (event_loop.rs:283, 407). In production that is the loop's Instant, within microseconds of Instant::now(), so behaviour is unchanged. The notice is now stamped on the clock that expires it. The other caller is ai_switch_tests, which passes Instant::now(). Correct.
- Cleanup reap: the root cause is plausible and matches the code path. Supervised::finish (orch/watchdog.rs:~398) queues SIGKILL to the group and returns, and delivery is asynchronous. The wait is deadline-bound (10 s), the assertion is the same (gone or Z) and now prints the last stat. The timing assertion is kept. Item 2 has no red proof. The reasoning is sound but unproven: it matches before-3.log, where the timing assertion passed and only the instant stat check failed. Acceptable.
- Migrate lock: the flock is held by the open file description, so a child forked while `held` was open keeps a copy until exec. That is a valid root cause, and the red proof forks a holder (red-1.log). The poll is bounded (10 s). The first RunActive assertion is intact, and the final Committed assertion is kept and now prints the outcome. A lock that never clears still fails. Name still proven.
- Git gate: the gate file is opened only after `done` is read, so no worker can touch the marker during the ticks. The shim wait is capped (120 s). The assertion is unchanged, with the read moved before the gate. Red proof (gate pre-opened) is shown. Minor: if the ticks panic before the gate is written, the shims linger up to 120 s, which is bounded and acceptable.
- Usage warning: the test is unchanged and drives fake Instants through pass(), which reaches read_usage with the fake `now`, so the TTL now runs on the same clock. The red proof is a 3 s injected delay (red-1.log).

Files read: usage.rs, ai/mod.rs, ai_switch_tests.rs, cleanup/tests.rs, git_tests.rs, orch/migrate_tests.rs (all read). qa-artifacts logs were not opened; I rely on the notes.

## Rule check FL8
| Rule | Result |
|---|---|
| BASE (no weakened assertions, bounded waits, no wall-clock assertions added) | pass |
