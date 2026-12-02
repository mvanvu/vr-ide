# S4c: remote_file_tests under load (test-only)

Worktree: .claude/worktrees/s4c (branch team/s4c), target dir target-s4c. Logs: .ai-dev-team/workspace/qa-artifacts/S4c/. Changes are unstaged. Status: DONE.

## Cause
The tests drive commands that run place jobs and assume each job's answer is applied inside `place_jobs::JOB_WAIT` (300 ms). On a loaded machine a job outlasts it, so the answer arrives late. It was not only save_as: open, save, answer and close helpers, the rename return value and a drawn status line were affected as well.

## Change (only crates/vr-ide/src/remote_file_tests.rs)
- `quiet(app)`: runs `settle` until `pending == 0` or a dialog is open, with a 20 s deadline (a bound, not a sleep). It does nothing while the link is cut.
- `Link` wrapper around the testkit handle: `cut`/`heal` set a thread-local `HELD` flag (each test runs on its own thread), so the late tests (cut link, answer after `JOB_WAIT`) keep the forced late path; only un-cut steps wait.
- `open`, `answer` and the new `run(app, cmd)` (replacing `app.run_command(<cmd>, CmdArgs::None)` for save, save_as, close, quit, reload, paste) call `quiet`.
- `remote_file_rename_then_a_server_change_then_save_asks`: `rename_in` answers `Ok(None)` when late; it now accepts `Ok(Some(b))` or `Ok(None)`, then waits and checks the server outcome (b.txt exists, a.txt gone) and the tab path, as before. This is the one place a check moved from the sync return to the outcome; the outcome checks are stronger than the return value, which is a timing artifact.
- `remote_file_link_prompt_in_vietnamese_at_80x24`: waits for `pending == 0` before drawing, so the snapshot has no "waiting for the server" line.
- No assertion removed or weakened otherwise; production code and JOB_WAIT unchanged; the late tests are unchanged.

## Evidence (qa-artifacts/S4c/)
- Red under load (64 `yes` loops, load ~72, before the fix): red-run1.log, 16 of 45 failed (red-run2/3.log are older runs from the first, lighter attempt, which stayed green or failed fewer).
- Unloaded after: fix-unloaded.log, 45 passed.
- 64-loop batch after the first fix (attempt1/): 8 of 9 runs red, which found the rename and Vietnamese snapshot causes above. The explorer_operations_never_wait 2 s timing bound also tripped once at load 72; it is a "never waits on a hung link" bound, left unchanged (not a job wait).
- Green under load: loaded-run1..10.log, loaded-summary.log: 10/10 runs `45 passed; 0 failed` with 16 `yes` loops running in the slot and the tests at nice +9 below them (run-time 4.5-11 s). Heavier 64-loop load was stopped at the leader's request (it starved other slots); the 64-loop green was not completed (niceequal/ holds the earlier 10/10 at a milder load).
- Related set `remote_file_tests place`: 222 passed (related-lib.log). `--test remote_guard`: 11 passed (related-remote_guard.log).
- Guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`: rc 0 (guard.log).
- `git diff | grep -nE '\|\| true|&& false'`: 0 matches (diff-grep.log).
- Nothing left running: `pgrep -c yes` = 0; no cargo or test process of mine alive.

## Rule compliance
| ID | Result | Note |
|----|--------|------|
| BASE-10 | pass | related tests plus mapped guards only |
| BASE-14 | pass | no sleep/poll loops; background tasks, resumed on finish |
| BASE-15 | pass | stopped only my own pids, never by name |
| BASE-16 | pass | reused the existing `settle` helper; `quiet`/`run` are thin wrappers over it |
| BASE-17 | pass | no SDK or tool installed |
| BASE-19 | pass | notes file created and kept current |
| BASE-45 | pass | no assertion loosened; the one moved check (rename return) is replaced by stronger outcome checks, and the late tests keep their forced path |
| COST-9 | pass | load loops and runs all stopped, confirmed with `pgrep -c yes` = 0 |
| USER-1 | n-a | replies to the user are the leader's |
| USER-13 | pass | "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user": test-only change; waiting is decided by code (condition plus bounded deadline), no model or user choice; production untouched |
| USER-14 | pass | "No AI attribution": nothing committed, no attribution lines |
| D125 | pass | read nothing under ~/.local/state/vr-ide besides invoking run-heavy.sh |

Counts: pass 10, n-a 1 (USER-1; the rule text is not in this brief, so only IDs I could verify are listed).

## Decisions (user away)
- Fix in the helpers (`open`, `answer`, `run`) rather than per-test waits: one place, and the cut-link flag keeps the intended late paths.
- Left the 2 s "never waits" timing bounds alone (unrelated to JOB_WAIT; out of scope).

## Merge check
Worktree .claude/worktrees/s4c (team/s4c, master merged). Logs: .ai-dev-team/workspace/qa-artifacts/S4c/merge/. Diff vs master: crates/vr-ide/src/remote_file_tests.rs only (changed.txt).
- cargo fmt --all --check: pass
- cargo clippy --workspace --all-targets -- -D warnings: pass
- cargo test -p vr-ide --lib: 2415 passed, 1 failed (ai::team::tests::team_cleanup_at_start_runs_on_its_own_thread), 13 ignored
  - Known load flake: passes alone (rerun.log, 1 passed) and the diff does not touch ai::team. Accepted.
- cargo test -p vr-ide --test remote_guard: 13 passed, 0 failed
Result: MERGE_OK
