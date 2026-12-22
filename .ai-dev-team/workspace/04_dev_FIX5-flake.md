# FIX5-FLAKE ctrl_up_and_ctrl_down_scroll_from_command_to_command flake
- Files changed: crates/vr-ide/src/terminal_marks_tests.rs (only).
- Cause (test defect, not product): `marked_app` waited for "`marks` marks, the last one pending". This test asks for 1 mark, which the first prompt (A seen, rest not printed) already satisfies, so ctrl+up ran before there was history. Reproduced: a `sleep 1` in the shell script after the first prompt failed it at "scrolled back to the last command" (qa-artifacts/FIX5-flake/red.log).
- Change: the shell prints an OSC 2 title `printed` after its whole script; the helper also waits for that title (written under the terminal lock, so it arrives with the grid and marks). Count and pending checks are kept; no sleep added. All three users of the helper are covered. A prompt drawn twice cannot end the wait early (the title comes last); a slow runner keeps the 10 s deadline.
- Commands and results:
  - delayed scripts (ctrl test after the first prompt, three-mark test after the third prompt's A) with the fix: 9 passed, 1.04s (delayed-green.log); delays then removed.
  - final: `run-heavy.sh cargo test -p vr-ide --lib -- terminal_marks` -> 9 passed, 0 failed (green.log); the fixed test 20 times from the built binary -> passed 20/20 (loop.log).
  - guard: `cargo fmt --all --check` exit 0; `run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` exit 0 (clippy.log).
- Deviations: one intermediate restore copy still held the ctrl test's delay; seen (test still took 1.04s), removed, and every final check rerun afterwards.
- Out-of-scope: an untracked `dist` symlink (to the main tree's dist, dated before this task) is in the worktree; left as is.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| "output finished" signal | terminal_tests.rs helpers, vr-term snapshot | used the existing grid title; no new helper |

## Failure cases
- slow runner: test terminal_marks_tests::ctrl_up_and_ctrl_down_scroll_from_command_to_command (proved with a temporary delayed script)
- prompt drawn twice / half-printed screen: same helper, the title is printed after everything
- client lifecycle, server, file cases: n-a: test-only change

## Self-review
- The title changes the fake tab's grid only; no assertion in the three tests reads the tab title.
- Title and marks are read in one `snapshot_marked` under the terminal lock.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | git diff: terminal_marks_tests.rs only |
| BASE-3 | pass | red.log: fails with the delayed script before the fix |
| BASE-4 | pass | Commands section; logs in qa-artifacts/FIX5-flake/ |
| BASE-5 | pass | tests and clippy through run-heavy.sh |
| BASE-6 | pass | two short English comments in the diff |
| BASE-25 | pass | guard lines in Commands, both exit 0 |
| BASE-37 | pass | flake reproduced deterministically before the fix (red.log) |
| BASE-38 | pass | cargo fmt --all --check exit 0 |
| BASE-51 | pass | orig.rs copied before the experiment; final file equals fixed.rs (cmp printed same) |
| BASE-54 | pass | logs and copies only in qa-artifacts/FIX5-flake/ |
| BASE-56 | pass | one constant and one wait condition |
| COST-1 | pass | run-heavy.sh on cargo build, test, clippy and the loop |
| COST-3 | pass | no shell sleep or polling |
| COST-26 | pass | only the terminal_marks tests |
| COST-31 | fail | sections exist, but were written after the change, not before it |
| BASE-19 | fail | notes created at the end of the task, not at its start; cannot be redone |
| COST-8 | fail | test file edited with a perl script and sed instead of the Edit tool; result checked by git diff |
| COST-16 | pass | output in logs under qa-artifacts/FIX5-flake/, only summary lines read |
| USER-21 "no names of the user's other projects or hosts" | pass | diff and notes name none |
| USER-28 "check after the last edit" | pass | green.log, loop.log, clippy.log ran after the last edit |
| USER-29 "no sleep-and-tail polling" | pass | every command ran in the foreground |
| USER-31 "no permission prompts; write only in the worktree and the team workspace" | pass | writes only there |

n-a: BASE-2 (no contract) · BASE-7, BASE-24 (no commit or git index command) · BASE-8, BASE-17 (no dependency or install) · BASE-9, BASE-21, BASE-23, BASE-41, BASE-43 (no input, secret or access path) · BASE-10, COST-4, COST-9 (merged into other rules) · BASE-11 (no tree-changing git command) · BASE-12, BASE-13 (nothing outside the given folders written or deleted) · BASE-14, BASE-15, COST-5 (no background task or process to stop) · BASE-16 (no new reusable code) · BASE-18, BASE-22, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33 (no agent, name, rewrite, shared data, third-party code or outward system) · BASE-20 (nothing removed) · BASE-34 (nothing blocked) · BASE-35, BASE-52 (leader) · BASE-36, BASE-39, BASE-40, BASE-42, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-53, BASE-55 (no app, schema, settings, external system, spec or stored value involved) · BASE-50 (not a verifier) · COST-2 (developer role only) · COST-6, COST-7, COST-19, COST-20, COST-21, COST-24, COST-30, COST-32 (qc or audit) · COST-13, COST-15, COST-17, COST-18, COST-23, COST-25, COST-37, COST-38, COST-39 (no helper script, snapshot, image, long run, load or environment failure) · COST-10, COST-11, COST-28 (no e2e) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-33, COST-34, COST-35, COST-36, COST-40 (leader)
