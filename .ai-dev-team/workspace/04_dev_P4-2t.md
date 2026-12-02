# P4-2t: deterministic team_cleanup tests

- Progress: reproduced (full lib run 1 of 3 failed at team_tests.rs:519 flock WouldBlock; the 20x `ai::team::tests --test-threads=16` loop was 0/20 before the fix, so it does not reproduce this); fixed; verified.
- Root cause: each test already has its own state dir. The flake is a lock fd copy inherited by a child that another test thread forked and has not exec'd yet, so a lock dropped by the test is briefly still held. Test-only; no production defect found.
- Fix (crates/vr-ide/src/ai/team_tests.rs only): `wait_for` helper (condition poll, 20 s deadline). Used for the exclusive probe lock and the launch in `team_cleanup_gives_up_a_hung_scan_and_frees_the_lock`, and for the launch after the lock is released in `team_launch_reports_busy_while_cleanup_holds_the_lock`. No assertion loosened; the same conditions are still required, now with a bounded wait.

## Evidence
- fmt + clippy guard as written: exit 0.
- 20x team tests loop (16 threads): failed runs 0/20.
- Full `cargo test -p vr-ide --lib` x2: 2410 passed, 0 failed (both).
- `--test remote_guard`: 13 passed.
- `git diff | grep -nE '\|\| true|&& false'`: empty.

## Rule compliance
| ID | Rule | Status |
|---|---|---|
| USER-13 | "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | n-a (test-only change; production code unchanged) |
| USER-1 | Code, comments and repo files in English | pass |
| USER-2 | No AI attribution in commits/PRs | n-a (no commit) |
| BASE-45 | No assertion loosened | pass |
| COST-9 | Nothing left running | pass |

## Quick pass 1
- Review finding 1 applied: `wait_for(what, secs, f)` takes a deadline. In `team_cleanup_gives_up_a_hung_scan_and_frees_the_lock` both waits use 5 s (below the scan's 10 s `recv_timeout`); the launch wait in `team_launch_reports_busy_while_cleanup_holds_the_lock` keeps 20 s (no masking risk: it follows a plain drop of `held`).
- Red proof: team.rs copied aside, mutated so a thread keeps the exclusive lock 10 s after a timed-out scan, then restored with cp and checked with cmp (production unchanged; `git status` shows only team_tests.rs). With the mutation the test fails: `exclusive lock free: not met in 5 s` (qa-artifacts/P4-2t/red.log).
- Green (qa-artifacts/P4-2t/): green-hung.log (the hung-scan test passes), green-loop-1..20.log (20x `ai::team::tests --test-threads=16`: 0/20 failed), green-full.log (full lib: 2410 passed, 0 failed), guard.log (`cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`: exit 0).
- Earlier attempt kept for the record: guard-fmt-fail.log (a rustfmt wrap of one line, fixed with `cargo fmt --all`) and full-run1-unrelated-auto_clear-flake.log (one full run failed `ai::auto_clear::tests::a_handoff_clears_then_resumes_in_order`, outside the team tests and this change; the next full run was green).
- `git diff | grep -nE '\|\| true|&& false'`: empty.
