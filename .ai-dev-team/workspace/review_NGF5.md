# Review NGF5 — wait_program waits for the typed program (95aba91)

Tools available: Read, Bash (read-only use), Write (team workspace only), Skill, SendMessage, SubagentHandback.

## Findings
None (no blocker, major or minor).

Failure cases checked against the diff:
- Wait never ends / ends on the wrong process: `foreground()` returns the latest `fg` state (crates/vr-remote/src/pty.rs:199), and the loop re-reads `/proc/<pgid>/cmdline` on every 20 ms pass, so a group first sampled as the shell's pre-exec fork matches after its exec even with no new PtyFg event. `stty` and the `sleep 0.5` precursor in the red proof differ in argv and are skipped. The loop is bounded by `T` (10 s) and ends in a panic, so the test cannot pass without finding the program.
- Argv matching another process: the pgid comes from `tcgetpgrp` of this test's own pty, and the compare is exact, element by element (trailing NUL dropped). The only remaining risk is pid reuse inside one 20 ms pass, which does not matter in practice.
- Timeout message: names the argv it waited for and the last non-shell group with its cmdline. `None` means no non-shell group was seen, which still tells the reader the cause.
- Other callers: both callers (lines 1128 and 1177) are updated. The other `foreground()` uses talk to the scripted fake helper and do not call `wait_program`.
- Oracle: no assertion, bound or message in the test body changed. `/proc/{pid}` exists and `gone(pid, T)` now check `sleep 1000` itself. Before the fix, `gone` passed without testing anything whenever the helper had picked `stty`, so the LIFE oracle is stronger now.

## Files read
- git show 95aba91 (crates/vr-remote/tests/pty.rs)
- crates/vr-remote/tests/pty.rs:28-50, 160-200, 1091-1200
- crates/vr-remote/src/pty.rs:185-215 (foreground state)
- $TEAM_WS/04_dev_NGF5.md
- $TEAM_WS/qa-artifacts/NGF5/redproof.sh, redproof.log, load-run.sh, repro-nice.log (grep), final-load.log (grep)

## Rule check NGF5
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | redproof.log: old helper red at pty.rs:1135 `/proc/{pid}` assert (the gate failure) with a 500 ms precursor job; new helper `ok. 1 passed`. Natural red under load in repro-nice.log run 3 (`comm ""`); final-load.log 3x `22 passed` |
| Test oracle integrity / LIFE | pass | assertions unchanged; pid is now exactly `sleep 1000` (argv match), so the live and gone-after-tab-close checks test the real program; a match that is never found panics at T, so the test cannot pass vacuously |
| USER-21 | pass | diff comments, commit message and notes name no other project, customer, host, key file, account or company |

APPROVED
