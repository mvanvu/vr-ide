# Review P4-2t: CHANGES

Files read: crates/vr-ide/src/ai/team_tests.rs (diff, read), team.rs lock/cleanup sections (callee, read).
Tools: Read, Bash (read-only), Write, Skill, SendMessage, SubagentHandback.

1. [minor, test] team_tests.rs `team_cleanup_gives_up_a_hung_scan_and_frees_the_lock`: the 20 s `wait_for` on the probe lock and on `launch` is longer than the hung scan's own `held.recv_timeout(10 s)`. The test guards "a timed-out scan frees the lock". If a regression moved the lock into the scan thread, the lock would stay held only until that thread's 10 s timeout, then free, and `wait_for` would pass. The deadline-bounded wait masks the exact bug the test exists for. Fix: use a deadline below the scan's hold time (e.g. 5 s; fork-to-exec lasts ms) or raise the scan's hold above 20 s (it is released explicitly later). Add a `deadline` parameter to `wait_for`.

Checks:
- Root cause: correct and no product defect. All lock fds are O_CLOEXEC: `TeamLock::open` (both openat calls, team.rs:80-89) and the test `lock_fd`. No raw open/dup/try_clone in team.rs. flock belongs to the open file description, so a fork child not yet exec'd keeps it held. Production children do not inherit it.
- Other 6 cleanup tests: already covered by earlier retries (`cleanup_until_removed`, loop in `reads_processes_only_under_the_exclusive_lock`, loop in `at_start`). `unreadable_process` and `refuses_bad_dir` assert nothing is removed, so the race cannot fail them. No further exposure.
- `team_launch_reports_busy_while_cleanup_holds_the_lock`: wait only after `drop(held)`, Busy assertion unchanged; OK.
- No assertion loosened elsewhere (same conditions, bounded wait; failure still panics at 20 s).
- Evidence weak: qa-artifacts/P4-2t/ does not exist at /home/rainy/DEV/vr-ide (not found in the worktree either; I checked only the worktree path and the repo root). The notes admit the 20x loop did not reproduce the failure before the fix, so 20x green proves little; 1/3 red then 2/2 green is the only signal. Acceptable for a race, but note it.
- `grep -nE '\|\| true|&& false'` on the diff: empty.

Verdict: CHANGES (finding 1 only).

## Re-review of 98719c7: APPROVED
Finding 1 fixed: `wait_for` takes `secs`; hung-scan test uses 5 s for both waits (below the scan's 10 s hold), other test keeps 20 s. red.log shows the mutated product (lock held 10 s) failing with "not met in 5 s". Diff opens nothing new; grep for `|| true` / `&& false` empty.
