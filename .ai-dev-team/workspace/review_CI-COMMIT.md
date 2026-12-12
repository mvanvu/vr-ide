# Review CI-COMMIT

Verdict: **APPROVED**. Merge only after a CI run of this change passes (BASE-42; no Rust toolchain here, so nothing was compiled or run).

Tools available to me: Read, Bash (read-only use), Write (this file only), Skill, SendMessage, SubagentHandback.

## Findings
None (no blocker, major or minor).

## Cause claim checked against the code
- A stopped commit cannot leave `COMMITTING` set. `probe.rs:201` reads `stop.load(..) || COMMITTING.swap(true, ..)`. Because `||` short-circuits, a call made with Stop already set returns before the swap and never takes the slot. The only other way out of `commit_fs` after a successful swap is the spawned thread. That thread clears the slot (`probe.rs:213`) whatever the open or syncfs result was, and `probe.rs:217` clears it when the spawn fails. Stop during the wait (`recv_unless_stopped`) only drops the receiver. The thread still clears the slot when its syncfs ends. So the failure at tests.rs:232 is not a product defect in the stopped call.
- Only two tests in the lib binary call the real `commit_fs`, both in `cleanup/tests.rs` (`commit_fs_commits_a_folder_and_never_blocks_on_a_fifo` and `commit_wait_ends_at_stop_and_a_stopped_commit_returns_at_once`). The other places that reach the commit path use fake probes or never remove anything:
  - `commands/cleanup_tests.rs`: `QuietProbes`, `SlowCommit`
  - `cat/projects_tests.rs`, `cat/tools.rs`: `FakeProbes`
  - `ui/tests/welcome_tests.rs:2756`: `SysProbes`, but `cats: Vec::new()`, so no removal and no commit
- `tests/cleanup_latency.rs` uses `SysProbes` but runs as a separate binary, so it has its own static. It has no commit-timing assertion.
- The holder was therefore the folder test's own `syncfs` of the temp file system. The CI timestamps fit: the failure came at :52.34 after 2 s of retries, and the folder test passed at :53.20. The developer's measurement (3.39 s syncfs on ext4 with a concurrent writer) also fits.
- One correction to the notes. They say "any lib test that runs a removal with `Cleanup::default()` → `SysProbes` commits too", but no such lib test exists today. The note's wording is conditional, so it needs no change.
- The `committed` helper is the only retry wrapper around `commit_fs`. Its two callers (above) both get the fix. No other 2 s-capped helper wraps a commit. The `cond` helper (tests.rs ~297) handles flock release, not commits.

## Test oracle after the widening (2 s to `wait` = 30 s)
| Defect class the test was added for | Still caught? |
|---|---|
| Stop set → returns at once | Yes. `!commit_fs(.., &stopped)` plus elapsed < 1 s (tests.rs:235-236) does not go through the helper and is unchanged. |
| Stop during a long wait ends within a slice | Yes. Asserted directly on `recv_unless_stopped` (60 s wait, stop at 100 ms, took < 1 s; `STOP_SLICE <= 100 ms`). Unchanged. |
| A later commit without Stop still runs | Yes. A `commit_fs` that never returns true still turns red, now after about 30 s instead of 2 s. |
| A stopped commit must not leave the slot taken | Yes for a permanent leak (for example the operands of `||` swapped, or a return without clearing): the slot never frees, so the helper fails at 30 s. |
| Value / wait end / dropped sender end the wait | Yes. Direct `recv_unless_stopped` assertions, unchanged. |

What is lost: only a slot held for between 2 s and 30 s after a stopped call, for example a stopped call that still starts the syncfs and holds the slot until it ends. The old helper caught that only when the syncfs took longer than 2 s. That is the same busy-disk condition that made it flaky, and on a tmpfs `/tmp` it never caught it. So no defect class that the test caught reliably is lost.

Worst-case run time: a try that takes the slot just before `end` can wait up to `wait` again, so the total is at most about 60 s. That is acceptable for a failing path; a passing run costs nothing extra.

Gaps that predate this change (not findings; a test seam would be needed): neither test proves the slot is free right after a stopped call. Neither test exercises `commit_fs` stopped mid-wait, and neither checks that the error paths (missing, file, FIFO) free the slot, since all of those calls expect `false` anyway. A `#[cfg(test)]` reader for `COMMITTING`, asserted false after the stopped call and once the error-path threads have finished, would close these.

## Files read
- crates/vr-ide/src/cleanup/tests.rs: read (diff, lines 180-300)
- crates/vr-ide/src/cleanup/probe.rs: read (80-105, 155-226), not changed
- crates/vr-ide/src/cleanup/mod.rs 140-160, cleanup/cat/mod.rs 190-210, ui/tests/welcome_tests.rs 2745-2765, tests/cleanup_latency.rs (grep only): read to follow callers of the commit path
- $TEAM_WS/04_dev_CI-COMMIT.md: read

## Rule check CI-COMMIT
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff`: only cleanup/tests.rs, `committed` helper and its doc comment |
| BASE-2 | n-a | no contract touched |
| BASE-6 | pass | doc comment tests.rs:208-211 states the invariant (slot busy for seconds; a leaked slot still fails); no history words |
| BASE-7 | n-a | not committed; the leader commits |
| BASE-8 | n-a | no dependency change |
| BASE-9 | n-a | no input, auth or secret surface |
| BASE-16 | pass | existing helper changed in place; notes `## Reuse` table |
| BASE-20 | n-a | nothing removed |
| BASE-22 | n-a | no new names |
| BASE-25 | n-o | guard not run: no toolchain; it needs the leader's gate or CI |
| BASE-27 | n-a | the test writes only its own tempdir |
| BASE-32 | pass | Decision "Stop and quit never wait for a commit": probe.rs untouched; Stop assertions unchanged |
| BASE-35 | pass | USER-21: comment and notes name no other project, host or account ("a CI runner", "<ext4 dir>") |
| BASE-42 | n-o | test wait window changed (2 s → 30 s per helper call, same on local and CI runners); done only after the CI run of this change passes, which is not run yet |
| BASE-46 | n-a | test-only change |
| BASE-47 | n-a | no computed value changed |
| BASE-52 | n-a | no decision closes a request here |
| LIFE-1..11 | n-a | no CRUD entity or removal behaviour changed; test helper only |
| COST-* | self-attested | developer notes; no build run by the reviewer |

Project files written by the reviewer: none.
