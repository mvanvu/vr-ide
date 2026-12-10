# Review GF-EXITWAIT (test-oracle change, commit 0b511e6)

Origin (git log -S, commit 53eefec): bound and 200 ms checks were added with the replace-on-quit work to catch
(a) terminal restore after the replace wait, (b) recovery written after the wait, (c) the wait unbounded/overlong.

## Defect classes
| Class | Still caught? | Why |
|---|---|---|
| Wait skipped (shutdown_within returns at once) | yes | `took >= wait` kept |
| (a) Restore runs after the replace wait | yes, load-independent | restore after wait gives restored ~ took, so `restored + wait <= took` fails (wait 500 ms) |
| (b) Recovery written after the wait | yes | after ~ took, so `after + 500 <= took + 50` fails; the 50 ms slack covers mtime granularity |
| (a') Restore/recovery after the other exit_with waits (close_recent_files, terminal/git shutdown) but before the replace wait | no longer, but old test caught it only if those waits were slow in the test (queue empty, so ~0): not a real regression |
| (c) Wait overlong but finite (e.g. bound ignored, extra join, a per-file wait added) | NO | the 2 s bound is gone; any finite duration passes |
| (c) Wait infinite (hang) | NO as a failure | the test hangs; cargo has no per-test timeout, so it stalls the whole batch/CI run instead of failing. The comment "returning at all proves it is bounded" is true only for a reader waiting on it |

## Finding
[major] crates/vr-ide/src/event_loop.rs:~490 — "exit never hangs / the wait is bounded" is no longer asserted
Scenario: a change makes the replace wait ignore `bound` (or add a 10 s wait): the test still passes, or hangs the suite with no verdict. The rule requiring the weaker oracle to catch every original class is not met.
Fix: keep a generous, load-insensitive upper bound relative to the known waits, e.g. `assert!(took < wait + Duration::from_secs(30), "{took:?}")` (known sequential waits are ~0.5 s + 0.5 s; the load outlier was 3.18 s, so 30 s is ~10x). Optionally run `exit` on a scoped thread with a timeout so a true hang fails instead of stalling. Keep the new ordering checks as they are.

## Rule check
| Rule | Status | Evidence |
|---|---|---|
| Weaker-oracle agreement (written) | fail | class (c) not caught, see table; fixable with the bound above |
| Ordering checks (a),(b) | pass | sound, load-independent |
| BASE-50 (no project-tree edits by reviewer) | pass | only this file written |

## Files read
crates/vr-ide/src/event_loop.rs (exit_with, the test), crates/vr-ide/src/commands/search.rs (shutdown_within), commit 53eefec diff, 04_dev_GF-EXITWAIT.md


## Re-review (HEAD f2b67b6)
Diff adds `took < wait + 30 s` next to `took >= wait`. Class (c) finite-but-overlong wait is caught again (30 s is ~10x the known ~1 s of waits and ~9x the 3.18 s load outlier, so not load-sensitive in practice). A true infinite hang still stalls rather than fails (no per-test timeout); the optional timeout thread was not added, which is acceptable: a hang is visible as a stuck run, and the other classes are asserted. No new issue opened by the change.

Written agreement: with the ordering checks plus `wait <= took < wait + 30 s`, the test still catches restore-after-wait, recovery-after-wait, skipped wait and overlong wait; only an infinite hang is detected by the batch stalling, not by an assertion.

| Rule | Status | Evidence |
|---|---|---|
| Weaker-oracle agreement (written) | pass | above |

APPROVED
