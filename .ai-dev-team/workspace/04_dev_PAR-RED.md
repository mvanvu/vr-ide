# PAR-RED 3 vr-ide lib tests fail only in parallel runs

Worktree `.worktrees/parred`, branch `team/par-red`, base master 5749c17f. Mode: bug (reproduce first).

## Progress
- Read the failing tests (`crates/vr-ide/src/commands/cleanup_tests.rs` clean-all tests, `crates/vr-ide/src/ssh/tests.rs` rlock tests), `ssh/recent.rs::with_lock`, `commands/cleanup.rs` poll/apply.
- Hypothesis test 3: the lock fd is CLOEXEC, but a child forked by another test thread between open and close keeps a copy of the open file description until it execs, so a check right after the drop can see the lock still held.
- Hypothesis tests 1-2: `Failed("")` comes from `poll` when a worker thread ended without its last message (a panic) — need the panic text from a red run.
- Root cause found by reading (tests 1-2): `poll` decides "a worker that ended without its last message" from the messages drained in the *same* poll only. A pass sends ScanDone/RunDone, the poll drains it while the thread is still dropping its log and run lock, and the next poll finds the thread finished with no new message -> pushes `Failed("")` -> `Phase::Failed("")`. In the meantime `busy()` (worker kept) also makes `r` and the confirm answer (`confirmed` returns while busy) be ignored. Real product defect (a user's finished scan can turn into "ended"; a rescan key can be dropped). Load lengthens the window, hence parallel-only.
- Root cause (test 3 + sibling): `list_lock_free` checks once, right after the change; a child forked by another test thread (they spawn shims/tools) while the lock fd was open holds a copy until its exec. Same pattern already documented in `cleanup/tests.rs::eventually` and `session.rs` lock retries. Not a product defect: the fd is CLOEXEC, other windows retry for LOCK_WAIT.
- Red tests written: `commands::cleanup::tests::cleanup_view_a_pass_still_ending_after_its_last_message_keeps_its_result`, `ssh::tests::rlock_a_child_forked_during_a_change_lets_the_lock_go_at_its_exec` (helper `session_tests::child_paused_before_exec_of` generalized from `child_paused_before_exec`).
- Red run (red1, full `--lib`, parallel, new tests already in, product unchanged): 15 failed. Mine/same cause: the 2 new tests (red for the right reason: `not "ended"` left Some(Failed("")); `free once the child runs its program`), tests 1 and 2 of the brief (1746 Failed(""); 1628 settle Listed), plus two more cleanup view tests with the same cause: `cleanup_view_shows_each_result_and_the_summary_counts_failures` (858 settle Done) and `cleanup_view_waits_for_another_pass_holding_the_run_lock` (1165 settle Listed). Not mine (load timeouts / other lock tests): see "Out-of-scope".
- Fix written: `commands/cleanup.rs` (`finish`, `begin`, `poll`), `ssh/tests.rs::list_lock_free` (bounded 2 s wait), `ssh/recent.rs` doc line. rustfmt --check clean on the changed files. Started 3 full `--lib` runs (green1..3).
- 3 full `--lib` parallel runs after the fix (green1..3): the 8 tests below ok in every run (8/8 x3); every `commands::cleanup::tests` (44) and `ssh::tests` (37) test ok in all three. Other failures: not mine (see Out-of-scope).

## Summary
- Files changed:
  - `crates/vr-ide/src/commands/cleanup.rs` — product fix: new `finish` (a pass closes its log and lets go of the run lock, then sends its last message); `scan_pass` / `run_pass` end through it; `begin` lets go of the lock before its log-open `Failed`; `poll` lets go of a worker as soon as its last message (ScanDone / RunDone / Busy / Failed) is in, joining it only if it already ended, and still turns a worker that ended without one into `Failed("")`.
  - `crates/vr-ide/src/commands/cleanup_tests.rs` — new test + helpers `start_pass`, `thread_ended`.
  - `crates/vr-ide/src/ssh/tests.rs` — `list_lock_free` waits up to 2 s for the lock (doc says why); new test.
  - `crates/vr-ide/src/session_tests.rs` — `child_paused_before_exec_of(pause, argv)` generalized from `child_paused_before_exec` (which now calls it with `/bin/true`; its one caller unchanged).
  - `crates/vr-ide/src/ssh/recent.rs` — doc line of `with_lock` made exact ("a child started meanwhile keeps it only until its exec"); no code change.
- Tests added:
  - `commands::cleanup::tests::cleanup_view_a_pass_still_ending_after_its_last_message_keeps_its_result` — a pass whose thread is parked after its last message: Listed stays Listed once the thread ends (old code: `Failed("")`), `r` right after a run's Done rescans (old code: key ignored while busy), a pass ending with no last message still gives `Failed("")`.
  - `ssh::tests::rlock_a_child_forked_during_a_change_lets_the_lock_go_at_its_exec` — a child forked while the lock is held and paused 300 ms before exec: the lock is free once it execs, while its program (`/bin/sleep 3`) still runs (proves close-on-exec, so the 2 s wait in `list_lock_free` cannot hide a descriptor that leaks into children).
- Deviations: two more cleanup view tests had the same cause and are fixed with it (`cleanup_view_shows_each_result_and_the_summary_counts_failures`, `cleanup_view_waits_for_another_pass_holding_the_run_lock`, both red in red1). `session_tests.rs` touched for helper reuse.

## Root cause
1. Tests 1-2 (product defect, fixed in product). `poll` checked "the worker ended without its last message" only against the messages drained in the same poll. Sequence: the pass sends ScanDone/RunDone; a poll drains it while the thread is still dropping its log and run lock -> phase Listed/Done; the next poll sees the thread finished with no new message -> pushes `Failed("")` -> `Phase::Failed("")`. Until that second poll the view also kept the worker, so `busy()` was true: `r` (rescan) and `confirmed` (the Clean all answer) were silently ignored. Under a 32-thread parallel run the thread is often parked between the send and its end, hence parallel-only. For a user: a finished scan could turn into the "ended" state with an empty message, and a rescan key or confirm answer right after a pass could be dropped. Not linked to the CI-COMMIT `COMMITTING` slot: these view tests use `QuietProbes` and fake categories; no commit runs.
2. Test 3 and sibling (test isolation; product behaviour correct). `list_lock_free` tried the flock once, right after the change returned. Other lib tests spawn processes all the time; a child forked by another thread while `with_lock` had its lock descriptor open holds a copy of that open file description until its exec closes it (O_CLOEXEC). If the check runs in that window it sees the lock held. Same mechanism already recorded in `cleanup/tests.rs::eventually` and `session.rs` (lock retries). The product is fine: the fd is close-on-exec and other windows retry for `LOCK_WAIT`.

## Why no oracle is loosened
- Cleanup: every assertion of the failing tests is unchanged; the fix is in the product. The new test keeps the panic path (`Failed("")` when a pass ends without its last message).
- `list_lock_free` now waits up to 2 s. A defect it guards still fails: a lock this process leaks (fd not dropped, a panic keeping it) stays held forever; a lock fd that is not close-on-exec stays held by the child's program, which the new test makes run 3 s (> 2 s) after exec. The new test is red with the old single try (red1) and green with the wait; it would be red if `OFlags::CLOEXEC` were removed from `with_lock`.

## New states
- A pass thread left to return after its last message (the view drops its JoinHandle): it holds nothing then (log closed, run lock let go in `finish` before the send), so quit (nothing to wait for; `shutdown_within` waited only for log lines, now written before the message), Esc/Stop (no pass left to stop), a second pass (its `begin` takes the free lock), a concurrent writer (none: the log is closed) and a hung call (the thread only drops in-memory values) cannot lose data or leave the view stuck. Covered by the new cleanup test (rescan right after Done).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| child holding fds between fork and exec | `grep -rn close-on-exec src` | reused `session_tests::child_paused_before_exec`, generalized to `_of(pause, argv)` |
| bounded wait for a lock let go | `cleanup/tests.rs::eventually` | same pattern (2 s, private there) written inside `list_lock_free` |
| starting a pass with a custom body | `commands/cleanup.rs::spawn` | reused |

## Failure cases
- Shared process-wide state between parallel tests: `n-a` for cleanup view tests (each has its own tempdir state and fake categories; no static, env var or fixed path involved) — the failure was a product race, test `commands::cleanup::tests::cleanup_view_a_pass_still_ending_after_its_last_message_keeps_its_result`.
- Fd inherited by a child forked by another thread: test `ssh::tests::rlock_a_child_forked_during_a_change_lets_the_lock_go_at_its_exec`.
- A pass that panics without its last message: test `commands::cleanup::tests::cleanup_view_a_pass_still_ending_after_its_last_message_keeps_its_result` (last part).
- Another writer between check and write / crash halfway: `n-a` — no write path changed (log closed earlier, not written differently).
- Server/API, client screen cases: `n-a` — TUI worker and test helpers only.

## Self-review
- `finish` is the only path a begun pass ends by; `begin`'s early returns hold nothing when they send (lock let go before the log-open Failed). `grep -n "tx.send(Msg::" commands/cleanup.rs` checked: no other last message.
- `poll`: `ended` is read before draining, so an ended worker's messages are all drained in that poll (unchanged reasoning); a worker with its last message in is dropped whether or not its thread ended.
- Comments say what the code does; lines <= 100; rustfmt --check clean.

## Out-of-scope issues noticed (not mine)
Failed in the full parallel runs, in code this task did not touch (remote place / explorer / syntax workers, timing under load):
- red1 + green: `remote_explorer_tests::{remote_explorer_operations_change_the_server_and_never_the_decoy, remote_explorer_marks_a_missing_root_from_the_server_answer, remote_explorer_new_file_on_a_disconnected_place_is_refused_before_the_prompt, remote_explorer_delete_asks_delete_permanently_on_host_and_deletes_on_the_server, remote_explorer_dialog_place_is_fixed_when_it_opens, remote_explorer_change_on_the_server_shows_within_two_seconds}` — e.g. "no row /tmp/.tmp…/ws/b.txt", "File operation on devbox: waiting for the server…", "not shown within 2 s (2.41 s)".
- `remote_lifecycle_tests::close_hangs_up_the_login_after_the_helper_and_the_master` (all 4 runs) — "one close, the login still running and the helper already ended: left [(true, false)] right [(true, true)]"; `remote_lifecycle_tests::disconnect_one_of_two_hosts_leaves_other` — "bob@h's helper ended: left Connected right Closed"; `remote_forget_tests::forget_live_place_disconnects_first_and_removes_helper` — "the helper had ended when its removal ran: left Some(Connected)".
- `remote_git_tests::{remote_git_hostile_blame_author_and_summary_are_drawn_sanitized, remote_git_branch_and_ahead_behind_come_from_the_server_and_follow_its_git_folder}` — "timed out waiting for inline blame / branch".
- `explorer_tests::drop_nested_keeps_order_and_scales` (explorer_tests.rs:1229).
- `syntax_tests::{a_landed_parse_asks_the_event_loop_to_redraw, a_frame_cut_by_the_query_budget_asks_for_one_follow_up}` (red1 only) — "notify did not fire", "the frame was not cut".
- `legacy::tests::an_account_in_use_is_skipped_and_reported` (red1 only, legacy/tests.rs:774) — after `drop(held)` the second pass still reports "its account is in use"/"its lock is held": very likely the same fork-before-exec mechanism as test 3 (the test's own held lock fd copied into a child another test forked); suggest its own task with the same bounded wait or `child_paused_before_exec` proof.
- Not-mine rerun once (filtered: remote_explorer_tests remote_lifecycle_tests remote_forget_tests remote_git_tests explorer_tests::drop_nested legacy::tests::an_account_in_use syntax_tests): 113 passed, 3 failed — `remote_explorer_tests::remote_explorer_operations_change_the_server_and_never_the_decoy` (370: "...File operation on devbox: waits for the earlier server call on this file"), `remote_explorer_tests::remote_explorer_marks_a_missing_root_from_the_server_answer` (485: `["SSH: devbox", "ws"] /`), `remote_lifecycle_tests::close_hangs_up_the_login_after_the_helper_and_the_master` (1050). All three failed in red1 too, before the product fix, and none of them goes through the changed code (cleanup view passes, `ssh::tests` helpers, the new `child_paused_before_exec_of`) -> not mine. The rest passed on rerun (load-timing).
- Clippy: `cargo clippy -p vr-ide --all-targets --locked -- -D warnings` -> exit 0.

## Commands run + result (trimmed)
```
# red1 (new tests in, product unchanged), full lib, parallel
$ CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/PAR-RED/target $TEAM_BIN/run-heavy.sh cargo test -p vr-ide --lib --locked
cleanup_tests.rs:2764 not "ended"  left: Some(Failed(""))  right: Some(Listed)      <- new test
cleanup_tests.rs:1746 Enter on Cancel runs nothing  left: Some(Failed(""))          <- brief test 1
cleanup_tests.rs:1628 assertion failed: settle(.. Phase::Listed)                     <- brief test 2
cleanup_tests.rs:858 / :1165 settle(.. Done / Listed)                                <- same cause
ssh/tests.rs:907 free once the child runs its program                                <- new test
test result: FAILED. 1819 passed; 15 failed; 10 ignored; finished in 149.54s
# green1..3 (fix in), same command
green1: test result: FAILED. 1829 passed; 5 failed  (all remote_explorer/remote_lifecycle, not mine)
green2: test result: FAILED. 1828 passed; 6 failed  (remote_*, explorer_tests::drop_nested, not mine)
green3: test result: FAILED. 1825 passed; 9 failed  (remote_*, explorer_tests::drop_nested, not mine)
target tests ok per run: 8/8, 8/8, 8/8; commands::cleanup::tests 44/44 ok x3; ssh::tests 37/37 ok x3
$ rustfmt --edition 2024 --check commands/cleanup.rs ssh/recent.rs ssh/tests.rs session_tests.rs -> clean
$ ... cargo clippy -p vr-ide --all-targets --locked -- -D warnings -> Finished, exit 0
```
Logs: `$TEAM_WS/qa-artifacts/PAR-RED/{red1,green1,green2,green3,notmine,clippy}.log`; build dir `$TEAM_WS/qa-artifacts/PAR-RED/target` kept for the reviewer (remove that folder only). Nothing left running (all runs were foreground-in-background tasks that ended; the `/bin/sleep 3` child is joined by its test).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff: 5 files under crates/vr-ide/src, all on the found causes; 149+/18- |
| BASE-3 | pass | red1: both new tests red for the named reason; green1..3 green |
| BASE-6 | pass | comments describe behaviour, no history |
| BASE-14 | pass | long runs as background tasks, no polling loops |
| BASE-16 | pass | Reuse table: `child_paused_before_exec` generalized, `spawn` reused |
| BASE-19 | pass | notes created before the first change, progress lines kept |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | n-a | the workspace guard is the leader's gate; the brief asked for rustfmt on changed files + clippy -p vr-ide, both clean |
| BASE-38 | pass | rustfmt --check only on the changed files |
| BASE-51 | n-a | no temporary mutation or debug line; red came from tests written before the fix |
| BASE-54 | pass | builds/logs only in $TEAM_WS/qa-artifacts/PAR-RED |
| COST-1 | pass | every cargo command via run-heavy.sh, one at a time |
| COST-5 | pass | nothing left running |
| COST-26 | pass | full `--lib` only as the brief required (3 runs) + one filtered rerun of not-mine tests |
| COST-31 | pass | ## Failure cases filled |
| USER-20 | pass | USER-20 "one cargo process at a time, through run-heavy; nothing broader than `cargo test -p vr-ide --lib`": one cargo process at a time through run-heavy, nothing broader than `-p vr-ide --lib` / clippy -p vr-ide |
| USER-21 | pass | USER-21 "no names of the user's other projects, hosts, accounts or company — neutral placeholders": only neutral placeholders (example.com, devbox) |

## Round 1
Inputs: review APPROVED with 3 minors (`$TEAM_WS/review_PAR-RED.md`), qc QC_FAIL (`$TEAM_WS/05_qc_report.md` "## PAR-RED"). Base HEAD cbe549cf.

### Progress
- Read qc and review. The qc failure ("the rescan ran: Some(Busy)", cleanup_tests.rs:2774) and the two other cleanup flakes it saw (:1985 settle Done, :933 docker.started) have one shape: the next pass after a scan/run (a rescan, or the run right after `listed`) went `Busy` at `begin`: `RunLock::try_take` found the per-test run lock held. Nothing else in the test holds that tempdir's lock, so the holder is a copy of the just-released lock fd in a child forked by another test thread, before its exec (the same mechanism as test 3). The session-lock tests' own `child_paused_before_exec` keeps every fd of the process for 300-400 ms on purpose.
- Can a user hit it: yes. The window forks children from other threads (terminals, git, tools); a pass started while such a child still holds the copy (a rescan or Clean right after a pass, or Clean all's run right after its scan) was refused at once: the scan shows "Another cleanup is running", a run removes nothing and warns "another cleanup is running". Product defect, fixed test-first. The window's session lock already handles the same mechanism with short retries (`session.rs`).
- Wrote tests: `commands::cleanup::tests::cleanup_view_a_pass_right_after_another_waits_out_a_forked_childs_lock_copy` (defect 1/2), `cleanup::tests::the_run_lock_wait_ends_at_its_bound_or_at_stop_and_takes_a_lock_let_go` (new wait), `commands::cleanup::tests::cleanup_view_a_pass_sends_its_last_message_with_the_run_lock_let_go` (minor 3).
- Fix: `cleanup/lock.rs` `RUN_LOCK_WAIT` (1 s) + `RunLock::take_within(state, wait, stop)`; `begin` takes the lock through it with `ctx.stop`. `finish(held, log, send)` takes the send as a closure so its order is testable.
- Minor 4: `eventually` moved to `session_tests.rs` (next to `child_paused_before_exec`), used by `cleanup/tests.rs` and `ssh/tests.rs::list_lock_free`. Minor 5: the CLOEXEC test child runs `/bin/sleep 6`.
- Red by mutation (BASE-51, copies `qa-artifacts/PAR-RED/{lock.rs,cleanup.rs}.orig`): `take_within` -> single `try_take`; `finish` -> send before the drops. Running.
- Red (r1_red.log, filtered run with both mutations in): `cleanup_view_a_pass_right_after_another_waits_out_a_forked_childs_lock_copy` -> `Some(Busy)` at cleanup_tests.rs:2805 (the qc symptom); `the_run_lock_wait_ends_at_its_bound_or_at_stop_and_takes_a_lock_let_go` -> `started.elapsed() >= 100ms` failed (no wait); `cleanup_view_a_pass_sends_its_last_message_with_the_run_lock_let_go` -> left Some(false) right Some(true) "the lock is free when the last message goes out". Restored with `cp` from the copies, `cmp` identical for both files.
- rustfmt on the 6 changed files, `--check` clean. Started 3 full `--lib` runs + clippy (r1_green1..3, r1_clippy).

### Findings
1. qc defect 1 — fixed (product). Root cause above: the run lock copied into a child forked by another thread before its exec made the next pass `Busy` at once. `begin` now waits up to `RUN_LOCK_WAIT` (1 s), every 10 ms, ended early by Stop. Oracle unchanged: the round-0 test still asserts the rescan reaches Listed.
2. qc flakes `cleanup_view_a_failed_costly_reading_stops_that_categorys_readings_for_the_run` (:1985) and `cleanup_view_reload_during_a_run_is_refused_and_the_run_goes_on` (:933): same cause — both run `listed` then Enter + Remove at once; the run's `begin` found the scan's lock still copied in a forked child -> `Busy` -> Listed with "another cleanup is running", so `Done` / `docker.started` never came. Fixed by the same change; the new test's second half (a run right after) is this case.
3. Review minor (finish order not pinned) — fixed: `finish(held, log, send)` takes the send as a closure; `cleanup_view_a_pass_sends_its_last_message_with_the_run_lock_let_go` checks the lock is free inside it (red when the send is moved first). `begin`'s `drop(held)` before its log-open `Failed` is not pinned by a test (needs a log that fails to open while the folder is usable); with the lock wait a swap there could no longer make the next pass Busy anyway.
4. Review minor (duplicate wait) — fixed: one `session_tests::eventually`, used by `cleanup/tests.rs` and `ssh/tests.rs::list_lock_free`.
5. Review minor (CLOEXEC margin) — fixed: the child runs `/bin/sleep 6`, about 4 s past the 2 s wait; doc says why.

### New states (round 1)
The lock wait in `begin` (worker thread only, at most 1 s):
- Quit: `shutdown_within` waits for the worker within its bound as before; a pass still waiting for the lock holds nothing and gives up within 1 s.
- Stop / Esc: `ctx.stop` ends the wait at the next 10 ms step (test: `the_run_lock_wait_ends_at_its_bound_or_at_stop_and_takes_a_lock_let_go`); nothing runs, the view gets `Busy` as before.
- Another pass that really holds the lock: still `Busy` after 1 s (existing `cleanup_view_waits_for_another_pass_holding_the_run_lock` passes unchanged).
- A second request meanwhile: the view is busy (worker kept), so no second pass starts.
- A hung holder: the wait is bounded; each try is a non-blocking flock.
- Error halfway: an open/flock error ends the wait with `Failed`, as before.

### Round 1 evidence
```
# r1_red.log (mutations in: take_within = one try_take; finish sends first)
cleanup_tests.rs:2805 cleanup_view_a_pass_right_after_another_waits_out_a_forked_childs_lock_copy: Some(Busy)
cleanup/tests.rs:1753 the_run_lock_wait_ends_at_its_bound_or_at_stop_and_takes_a_lock_let_go: started.elapsed() >= 100ms
cleanup_tests.rs:2837 cleanup_view_a_pass_sends_its_last_message_with_the_run_lock_let_go: left Some(false) right Some(true)
test result: FAILED. 1 passed; 3 failed   (rlock_a_child_forked... ok)
# restored: cp from qa-artifacts/PAR-RED/{lock.rs,cleanup.rs}.orig; cmp identical
# r1_green1..3: cargo test -p vr-ide --lib --locked (full, parallel, via run-heavy)
run 1: 1827 passed; 10 failed (196 s)   commands::cleanup 46/46 ok, cleanup::tests 64/64 ok, ssh::tests 37/37 ok
run 2: 1832 passed; 5 failed  (108 s)   46/46, 64/64, 37/37
run 3: 1831 passed; 6 failed  (119 s)   46/46, 64/64, 37/37
# rustfmt --edition 2024 --check on the 6 changed files: clean
# cargo clippy -p vr-ide --all-targets --locked -- -D warnings: Finished, exit 0
```
Not mine (outside cleanup and ssh::tests, none goes through the changed code; load timing in kind):
- run 1: explorer_tests::drop_nested_keeps_order_and_scales; remote_explorer_tests::{remote_explorer_delete_asks_delete_permanently_on_host_and_deletes_on_the_server, remote_explorer_dialog_place_is_fixed_when_it_opens, remote_explorer_operations_change_the_server_and_never_the_decoy, remote_explorer_a_written_server_file_gets_its_row_in_the_section}; remote_forget_tests::forget_live_place_disconnects_first_and_removes_helper; remote_lifecycle_tests::close_hangs_up_the_login_after_the_helper_and_the_master; slash_tests::rename_of_a_server_file_renames_nothing_on_this_disk ("the server has no local-only.txt"); ssh_tests::sec_s16_a_stuck_probe_is_given_up_after_its_grace_period and ssh_tests::sec_s14_reserved_keys_never_reach_a_session_that_set_keyboard_modes (ssh_tests.rs:168 "waiting for full screen"; top-level `ssh_tests`, not `ssh::tests`).
- run 2: explorer_tests::drop_nested_keeps_order_and_scales; remote_explorer_operations_change_the_server_and_never_the_decoy; remote_file_tests::remote_file_link_prompt_in_vietnamese_at_80x24; remote_lifecycle_tests::{close_hangs_up_the_login_after_the_helper_and_the_master, a_hung_master_and_supervisor_do_not_hold_the_close ("the close took 875 ms")}.
- run 3: explorer_tests::drop_nested_keeps_order_and_scales; remote_explorer_tests::{remote_explorer_operations_change_the_server_and_never_the_decoy, remote_explorer_empty_root_check_never_waits_on_a_hung_link}; remote_lifecycle_tests::close_hangs_up_the_login_after_the_helper_and_the_master; supervise::shim::tests::the_wall_limit_kills_grandchildren_that_ignore_sigterm (shim.rs:564 `proc_stat(sleeper)` None); syntax_tests::a_frame_cut_by_the_query_budget_asks_for_one_follow_up.
- `git status` at hand-back: only the 6 files above modified, nothing untracked.

### Round 1 files
`crates/vr-ide/src/cleanup/lock.rs` (RUN_LOCK_WAIT, take_within), `crates/vr-ide/src/commands/cleanup.rs` (begin uses take_within; finish takes a send closure), `crates/vr-ide/src/cleanup/tests.rs` (new lock-wait test; `eventually` moved out), `crates/vr-ide/src/commands/cleanup_tests.rs` (2 new tests), `crates/vr-ide/src/session_tests.rs` (shared `eventually`), `crates/vr-ide/src/ssh/tests.rs` (`list_lock_free` via `eventually`; `sleep 6`).

### Round 1 rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the found cause, the review minors and their tests; 6 files, 160+/39- vs cbe549cf |
| BASE-3 | pass | r1_red: 3 new tests red for the named reason; r1_green1..3 green |
| BASE-6 | pass | comments describe behaviour |
| BASE-14 | pass | long runs as background tasks, no polling |
| BASE-16 | pass | one shared `eventually`; `child_paused_before_exec` reused |
| BASE-24 | pass | nothing staged or committed |
| BASE-38 | pass | rustfmt only on the 6 changed files |
| BASE-51 | pass | mutations from copies in qa-artifacts/PAR-RED, restored by cp, cmp identical |
| BASE-54 | pass | builds and logs only in qa-artifacts/PAR-RED |
| COST-1 | pass | all cargo via run-heavy, one at a time |
| COST-5 | pass | nothing left running |
| COST-26 | pass | filtered red run + the 3 full `--lib` runs the brief asked for |
| COST-31 | pass | New states (round 1) listed with tests |
| USER-20 | pass | USER-20 "one cargo process at a time, through run-heavy; nothing broader than `cargo test -p vr-ide --lib`": one cargo process at a time, nothing broader than `-p vr-ide --lib` / clippy -p vr-ide |
| USER-21 | pass | USER-21 "no names of the user's other projects, hosts, accounts or company — neutral placeholders": no names of other projects, hosts or accounts |

## Round 2
Inputs: qc QC_FAIL round 1 (`$TEAM_WS/05_qc_report.md` "## PAR-RED round 1"), review round 1 APPROVED with 1 minor (`$TEAM_WS/review_PAR-RED.md` "## Round 1"). Base HEAD 1ddf4dd7. Fresh developer (round 0-1 developer retired); hand-over read from this file.

### Progress
- Read the round 0-1 notes, the review and the qc section; read `cleanup/lock.rs`, `session_tests::{child_paused_before_exec, eventually}`, the lock tests in `cleanup/tests.rs` and every `RunLock` use in `commands/cleanup_tests.rs`.
- Finding 1 cause: `copy_in_a_child` takes the lock with one `try_take`. Its first call is on a fresh folder (no descriptor of that `run.lock` existed before, so no child can hold a copy); its second call comes right after the scan let go of the lock, and a child another test forked while the scan held it keeps a copy until its exec -> `None` -> `unwrap` panics at :2798. Same mechanism the test covers on the product side.
- Audit of every `RunLock` take in the two test files (round-1 tests and the rest):
  - `commands/cleanup_tests.rs:1154` (fresh folder) and `:2831` (fresh folder), `cleanup/tests.rs:1724, 1748` (fresh folders): not exposed.
  - `commands/cleanup_tests.rs:1163` (`cleanup_view_waits_for_another_pass_holding_the_run_lock`, round-0 era test): takes the lock right after the rescan let go of it -> same exposure as finding 1. Fixed with the same helper.
  - `commands/cleanup_tests.rs:2835` (`cleanup_view_a_pass_sends_its_last_message_with_the_run_lock_let_go`, round 1): the oracle's own `try_take` inside the send; a child forked by another test between `:2831` and the drop in `finish` keeps a copy -> `Some(false)`. Same exposure in the check, not the setup (see "Oracle" below).
  - `cleanup/tests.rs:1725, 1751, 1757`: held by the test's own `first` (deterministic); `:1732` already waits; `:1768` waits up to 30 s.
- Finding 2 cause: `take_within(.., 100 ms, ..)` with `first` held and Stop unset loops forever if the bound check is dropped. A scoped thread with `recv_timeout` would not help: `std::thread::scope` joins every scoped thread before it returns or unwinds, so the test would still hang. Fix: `first` is moved into a holder thread that lets go when told or after 5 s at the latest; a wait that ignores its bound (or Stop) then takes the lock and fails the `is_none` assertion within about 5 s.

### Failure cases (round 2)
- Fork-before-exec copy of a lock the test's last pass let go, met by a test's own take: `commands/cleanup_tests.rs::take_run_lock` (bounded 2 s wait via `session_tests::eventually`), used by `cleanup_view_a_pass_right_after_another_waits_out_a_forked_childs_lock_copy` and `cleanup_view_waits_for_another_pass_holding_the_run_lock`.
- Same copy met by the check inside the last-message send: `cleanup_view_a_pass_sends_its_last_message_with_the_run_lock_let_go` waits up to 2 s inside the send (finish is blocked there, so only a let-go before the send frees it); red with send-first mutant shown below.
- A test that hangs instead of failing: `cleanup::tests::the_run_lock_wait_ends_at_its_bound_or_at_stop_and_takes_a_lock_let_go` (holder thread lets go after 5 s at the latest; red within bounded time with the bound dropped, shown below). Other waits in the touched tests: `settle` (10 s), `eventually` (2 s), `take_within(30 s)` all bounded.
- Changes written (test code only): `commands/cleanup_tests.rs` new helper `take_run_lock(dir)` (one `try_take` retried through `session_tests::eventually`, 2 s) used at the two exposed takes (`copy_in_a_child`, and `cleanup_view_waits_for_another_pass_holding_the_run_lock` after Enter); the check inside the last-message send waits through `eventually`; `cleanup/tests.rs` lock-wait test holds `first` in a holder thread (let go when told, after 5 s at the latest). rustfmt --check on both files: clean.
- Red by mutation (BASE-51; copies `qa-artifacts/PAR-RED/r2_{lock,cleanup}.rs.orig`): `take_within` bound dropped (`|| (false && Instant::now() >= until)`), `finish` sends before the drops. r2_red.log: both tests red, the whole filtered run finished in 5.01 s (no hang). Restored with `cp`, `cmp` identical for both files; `git status` shows only the two test files modified.
- Started r2_green.sh (3 full `--lib` runs, `commands::cleanup::tests` 10x, clippy), sequential through run-heavy.
- r2_green1..3 (full `--lib`, parallel, 169-195 s: the slowest of all 14 logged full runs of this task): `commands::cleanup::tests` 46/46 and `ssh::tests` 37/37 ok in all three, incl. every test touched this round; `cleanup::tests` 63/64 in each: one timing test failed per run, neither touched nor going through changed code — `a_child_past_the_deadline_gets_term_then_kill_and_is_reaped_within_3_s` (runs 1, 3: tests.rs:884 "ended 366 ms / 386 ms after start, before the KILL": `sh` had not run its `trap '' TERM` by the 300 ms deadline, so TERM ended it) and `a_real_200k_tree_with_a_2_s_box_returns_within_2_3_s` (run 2: tests.rs:1224 "2.528 s"). Neither failed in the 11 earlier full runs (108-196 s). `commands::cleanup::tests` 10x: 46/46 each. clippy exit 0.
- Started r2_more.sh: one filtered rerun of those not-mine failures (skill: rerun once), then r2_green4..6 on the quieter machine.
- r2_notmine (filtered rerun once): the 3 cleanup-module timing failures pass on their own (3 passed, 7.97 s). r2_green4..6 (116-123 s): `commands::cleanup::tests`, `cleanup::tests`, `ssh::tests` 147/147 ok in each.

### Findings
1. qc (`copy_in_a_child` setup found the lock held, cleanup_tests.rs:2798) — fixed (test code). New helper `take_run_lock(dir)` takes the lock through `session_tests::eventually` (2 s); used by `copy_in_a_child` and by the same exposed take in `cleanup_view_waits_for_another_pass_holding_the_run_lock` (lock taken right after the rescan let go). The test still asserts the scan reaches Listed and the run reaches Done with something cleaned; product side unchanged (`begin` waits `RUN_LOCK_WAIT`).
2. reviewer (lock-wait test hangs if the bound is dropped) — fixed. `first` lives in a holder thread that lets go when the test tells it (part 3) or after 5 s at the latest, so a wait that ignores its bound or Stop takes the lock and fails `is_none` instead of hanging. A scoped thread with `recv_timeout` was not used: `std::thread::scope` joins its threads before returning or unwinding, so the test would still hang. On a failure the sender drops while unwinding and the holder lets go at once. Red within bounded time shown (r2_red: whole run 5.01 s).
   Audit asked with finding 2 — every other single `try_take`: only the check inside the send of `cleanup_view_a_pass_sends_its_last_message_with_the_run_lock_let_go` had the same exposure (a child forked by another test between the test's take and `finish`'s drop keeps a copy until its exec). It now waits through `eventually` inside the send. Why it is not loosened: `finish` is blocked in the send for the whole wait, so nothing `finish` does after the send can free the lock meanwhile; only a let-go before the send (or a foreign copy ending at its exec) does. The send-first mutant is still red every time (r2_red: `Some(false)` after the 2 s wait). The other takes are on fresh folders or held by the test itself (list in Progress).

### Round 2 evidence
```
# r2_red.log (mutations in: take_within bound dropped; finish sends before the drops)
cleanup/tests.rs:1760 the_run_lock_wait_ends_at_its_bound_or_at_stop_and_takes_a_lock_let_go: still held after the wait
cleanup_tests.rs:2855 cleanup_view_a_pass_sends_its_last_message_with_the_run_lock_let_go:
  the lock is let go before the last message goes out  left: Some(false)  right: Some(true)
cleanup_view_a_pass_right_after_another_waits_out_a_forked_childs_lock_copy ... ok
test result: FAILED. 1 passed; 2 failed; ... finished in 5.01s
# restored: cp from qa-artifacts/PAR-RED/r2_{lock,cleanup}.rs.orig; cmp identical (both)
# r2_green1..6: CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/PAR-RED/target $TEAM_BIN/run-heavy.sh cargo test -p vr-ide --lib --locked
run 1: 1826 passed; 11 failed (169 s)  cleanup 46/46, cleanup::tests 63/64*, ssh::tests 37/37
run 2: 1818 passed; 19 failed (195 s)  46/46, 63/64*, 37/37
run 3: 1826 passed; 11 failed (190 s)  46/46, 63/64*, 37/37
run 4: 1830 passed;  7 failed (122 s)  46/46, 64/64, 37/37
run 5: 1834 passed;  3 failed (115 s)  46/46, 64/64, 37/37
run 6: 1829 passed;  8 failed (119 s)  46/46, 64/64, 37/37
  * not mine, untouched timing tests: a_child_past_the_deadline_gets_term_then_kill_and_is_reaped_within_3_s (runs 1, 3),
    a_real_200k_tree_with_a_2_s_box_returns_within_2_3_s (run 2); rerun once alone: ok (r2_notmine.log)
touched tests (take_run_lock users, last-message test, lock-wait test): ok in all 6 runs
# commands::cleanup::tests 10x (r2_loop_1..10): 46 passed; 0 failed each (7.2-7.9 s)
# rustfmt --edition 2024 --check commands/cleanup_tests.rs cleanup/tests.rs: rc 0
# cargo clippy -p vr-ide --all-targets --locked -- -D warnings (r2_clippy.log): Finished, exit 0
```
Not mine (outside the three modules, none goes through the changed test code; load timing, all seen in earlier rounds' or qc's lists unless marked): remote_explorer_tests::{remote_explorer_operations_change_the_server_and_never_the_decoy (runs 1-6), remote_explorer_marks_a_missing_root_from_the_server_answer, remote_explorer_new_file_on_a_disconnected_place_is_refused_before_the_prompt, remote_explorer_delete_asks_delete_permanently_on_host_and_deletes_on_the_server, remote_explorer_dialog_place_is_fixed_when_it_opens, remote_explorer_empty_root_check_never_waits_on_a_hung_link}; remote_lifecycle_tests::{close_hangs_up_the_login_after_the_helper_and_the_master, disconnect_one_of_two_hosts_leaves_other}; remote_git_tests::{remote_git_branch_and_ahead_behind_come_from_the_server_and_follow_its_git_folder, remote_git_hostile_blame_author_and_summary_are_drawn_sanitized, remote_git_gutter_and_blame_come_from_the_server (NEW), git_scopes_to_active_place (NEW), remote_git_same_path_two_places_follow_their_own_place (NEW), remote_git_parent_repo_label_uses_the_server_home_not_the_local_one (NEW)}; remote_connect_ws_tests::{remote_connect_ws_added_notice_shows_server_names_safely, remote_connect_ws_add_nested_server_folder_is_refused_with_one_notice (NEW)}; remote_file_tests::remote_file_link_prompt_in_vietnamese_at_80x24; remote_search_tests::remote_search_opening_a_hit_selects_the_real_match_not_the_sanitized_width; slash_tests::same_path_decoys::rename_server_file_changes_no_disk_and_keeps_decoy_content (NEW); commands::terminal::remote::tests::remote_terminal_closing_the_tab_drops_the_link_control_when_its_signals_are_lost; cleanup::cat::docker::tests::hostile_and_malformed_output_is_handled_safely (docker.rs:2272, 21-27 s vs its 20 s bound; passes alone); legacy::tests::an_account_in_use_is_skipped_and_reported; supervise::shim::tests::the_wall_limit_kills_grandchildren_that_ignore_sigterm; syntax_tests::a_frame_cut_by_the_query_budget_asks_for_one_follow_up; explorer_tests::drop_nested_keeps_order_and_scales.
Suggested follow-up (not this task): `cleanup::tests::a_child_past_the_deadline_gets_term_then_kill_and_is_reaped_within_3_s` sends TERM at 300 ms, before a slow-starting `sh` may have run `trap '' TERM` under full load; a deadline that starts after the child wrote its pid file (or a longer first deadline) keeps its oracle (`took >= TERM_GRACE`) and removes the race.

### Round 2 files
`crates/vr-ide/src/commands/cleanup_tests.rs` (helper `take_run_lock`; used at two takes; last-message check waits inside the send), `crates/vr-ide/src/cleanup/tests.rs` (lock-wait test: holder thread). Test code only, 33+/6-. No product change.

### Reuse (round 2)
| Needed | Looked in | Result |
|---|---|---|
| bounded wait for a lock a forked child still holds | `session_tests.rs` (round-1 shared helper) | reused `session_tests::eventually` in `take_run_lock` and the send check |
| a holder that cannot outlive a failing test | `std::thread::scope` (rejected: joins before unwinding) | plain thread + `mpsc::recv_timeout(5 s)` |

### Self-review (round 2)
- `take_run_lock` asserts with a message that names the case; `OnceCell` keeps the lock from the one successful try (later tries never run: `eventually` returns on the first `true`).
- Lock-wait test: holder 5 s bound is past both 2 s elapsed bounds of parts 1-2, so a correct run never meets it; part 3 still proves a lock let go during the wait is taken; `holder.join()` at the end.
- No product file differs from HEAD (`git status`: the two test files only). Comments describe behaviour.

### Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | two test files, only the two findings and the one same-exposure check found by the asked audit; 33+/6- |
| BASE-3 | pass | r2_red: both changed checks red for the named reason with the mutants, bounded (5.01 s) |
| BASE-6 | pass | comments say what the code does |
| BASE-14 | pass | runs as background tasks, no polling or sleep loops |
| BASE-16 | pass | `session_tests::eventually` reused; Reuse table |
| BASE-19 | pass | Round 2 notes written before the first change, progress lines per step |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | n-a | the workspace guard is the leader's gate; brief asked rustfmt --check on changed files + clippy -p vr-ide, both clean |
| BASE-38 | pass | rustfmt only on the two changed files |
| BASE-51 | pass | mutations from copies r2_{lock,cleanup}.rs.orig, restored with cp, cmp identical |
| BASE-54 | pass | builds, logs and scripts only in $TEAM_WS/qa-artifacts/PAR-RED |
| COST-1 | pass | every cargo command through run-heavy.sh, one at a time |
| COST-5 | pass | nothing left running (all background tasks ended; test children are joined) |
| COST-26 | pass | filtered red run, the full `--lib` runs and the 10x loop the brief asked for, one filtered not-mine rerun |
| COST-31 | pass | Failure cases (round 2) each mapped to a test |
| USER-20 | pass | USER-20 "one cargo process at a time, through run-heavy; nothing broader than `cargo test -p vr-ide --lib`": one cargo process at a time, nothing broader than `cargo test -p vr-ide --lib` / clippy -p vr-ide |
| USER-21 | pass | USER-21 "no names of the user's other projects, hosts, accounts or company — neutral placeholders": diff adds no names of projects, hosts, accounts or companies |

notes-table check: every row ok except USER-20 and USER-21, which must quote the rule text from user-rules.md; reading that file under the state folder was denied to this developer, so the quotes above use the brief's wording; the leader can paste the exact text. Round-0 table: n-a reasons moved to the evidence column (format only).

DONE PAR-RED
