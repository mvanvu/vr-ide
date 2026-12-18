# TD-1 Make timing-dependent tests deterministic (consolidation)
Worktree /home/vu-dev/DEV/vr-ide-wt/td-1, branch team/td-1 at 9a2d8a46 (a0ebcdb5 plus master merged in). Decision: D-UX4-33.

## Summary
- 47 files across vr-core, vr-fs, vr-git, vr-search, vr-syntax, vr-server, vr-remote, vr-term, vr-ide: fixed sleeps replaced by waits on events, deadlines widened to generous bounds, lower bounds and product promises kept.
- Whole-workspace check on the merged branch: `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings` exit 0 (qa-artifacts/TD-1/ci-fast.log); `cargo check --workspace --all-targets` exit 0 (qa-artifacts/TD-1/check.log). Nothing in the merge with master needed a code fix; no code changed in this consolidation.
- No test suite run here (the leader runs the gate). Per-part repeat runs are in the part files.

## Per-crate tables (merged by reference; each holds before/after per test and the loop results)
| Crates | File | Runs |
|---|---|---|
| vr-git, vr-syntax, vr-core, vr-search, vr-fs | qa-artifacts/TD-1/part-A.md | each target 10x single-thread + 10x default: all pass (vr-git worker 9/10 before the race fix, 10/10 after) |
| vr-server | qa-artifacts/TD-1/part-B.md | capped proof 3x per changed target: all pass (full 20x loop stopped by the leader after 37 min) |
| vr-remote | qa-artifacts/TD-1/part-C.md | each target 10x + 10x: all pass; e2e_drop, e2e_install, e2e_sshd not-run (no built helper) |
| vr-term, vr-ide | qa-artifacts/TD-1/part-D.md | each target 20x: all pass |

## Product change list
- crates/vr-remote/src/session.rs: `SessionOptions::write_fail_grace` (default `WRITE_FAIL_GRACE`, 1 s, behaviour unchanged), carried in `Shared` and read by `writer_main`. `SessionOptions` is built only through `new()` in the workspace.
- Other files named earlier as possible product code (vr-git exec.rs, vr-server conn.rs and procs.rs, vr-core document.rs and watch.rs, vr-fs conformance.rs, vr-search project.rs and replace.rs, vr-ide folder_picker.rs and commands/search.rs): the part notes record test modules or test-support only (`PATIENCE` in conformance.rs); the reviewer reads a0ebcdb5 for this.
- Fixes needed for the merge with master: none.

## Open points
- vr-server tests/search.rs::search_cancel_returns_within_a_second: the name promises 1 s, the handler can answer after `WIND_DOWN` (1 s) plus a tick; bound is now 5 s. Leader may rename the test or the constant.
- vr-server conn.rs::conn_slow_frame_handling_is_not_client_silence keeps one wall-clock window (1.5 s); removing it needs an injected clock in `Conn::run`.
- vr-syntax highlight.rs `< 1 s` query-timeout bound and the incremental-vs-full ratio kept; vr-git diff.rs Myers deadlines (500 ms / 100 ms) are wall-clock in product code (minor, unchanged).
- vr-ide ssh_e2e test names still say `_within_2_s` while the bound is 20 s.
- vr-remote e2e_drop, e2e_install, e2e_sshd not run (need scripts/build-server.sh helper).
- Two test races fixed: vr-git worker.rs::queued_requests_for_the_same_target_are_superseded, vr-term/vr-ide `stuck_job` and alt_exit key write.

## Fix round 1
Progress:
- read review_TD-1.md and every cited test and product path (remote fixtures, store.rs LOCK_WAIT, vr-term hang_up, stuck_job, secret_store gate, vr-git worker batch, vr-server search cancel and fs_read, vr-search project_search_streams, vr-syntax drop test, flood tests, ssh_e2e names)
- edits done, rustfmt on the 16 changed files, test build exit 0 (qa-artifacts/TD-1/r1/build.log)
- green: each changed target 5x default threads, all pass (r1/green.out)
- red proofs: 9 product mutations, each target test fails, files restored by cp and cmp-equal (r1/mutants.out, r1/mut/*.log)
- clippy, fmt check, then cargo check last: exit 0

### Findings
| # | Finding | Result | How | Test evidence |
|---|---|---|---|---|
| 1 | major: NO_WAIT 20 s above the 10 s remote deadlines and LOCK_WAIT | fixed | new `git_tests::REMOTE_NO_WAIT` = half the shortest of `vr_remote::fs::CALL_DEADLINE` and `vr_remote::pty::START_DEADLINE` (5 s now, follows the constants), used at remote_explorer_tests.rs:285/:686, remote_file_tests.rs:264/:434/:732/:738, remote_terminal_tests.rs:315; store_tests.rs:1042 now `< LOCK_WAIT` (exact: the defect costs at least LOCK_WAIT); NO_WAIT doc no longer names a held link. remote_file_tests.rs:347 (FIFO) keeps NO_WAIT: its message check (`not a regular file`) catches a server read that times out | mutation: a sync `PlaceFs::is_dir` per root in `Explorer::reload_all` -> `remote_explorer_empty_root_check_never_waits_on_a_hung_link` FAILED "the UI waited 10.300609499s" (passes under the old 20 s); `with_wait` ignored -> `a_held_lock_ends_in_busy` FAILED "waited 2.000286378s: the 50 ms wait was not used"; green 5/5 |
| 2 | major: vr-term hang_up "without waiting" not measured | fixed | `t0` around `hang_up()` and `took < KILL_GRACE` restored (exact bound: a waiting hang_up takes the whole grace), status check kept | mutation: `hang_up` waits `wait_exit(KILL_GRACE)` -> FAILED "hang_up waited 300.073935ms"; green 5/5 |
| 3 | minor: stuck_job and secret_store gate hang a defect forever | fixed | `stuck_job` holds its sender for `STUCK_FOR` = 120 s, then ends; the fake `connect` gate is `recv_timeout(HOLD_CAP)` = 120 s; both above every bound of their tests | mutation: shutdown bound + 3600 s -> `shutdown_gives_up_on_a_held_apply_worker_and_names_the_file` FAILED after 120.0 s "shutdown waited 120.006504738s" (hung before); secret store answer wait `recv()` -> `a_hung_service_call_times_out_and_later_calls_queue_behind_it` FAILED after 120.0 s `unwrap_err()` on `Ok(None)`; green 5/5 |
| 4 | minor: vr-git reorder hides the batch-join case | fixed (recorded as known) | new test `a_request_batched_with_a_slow_head_runs_even_when_a_newer_one_follows`: Head (slow) running, then invalidate + Head + LineChanges(stale) queue into one batch, then a newer LineChanges arrives while the second Head runs; asserts the stale one is computed (Ok), not superseded. Product unchanged (out of TD-1 scope); impact: one stale diff after a slow git, its answer never the newest | green 5/5 (worker binary 10.1 s); documents current behaviour, so no mutation |
| 5 | minor: vr-server search cancel name and oracle | fixed | renamed `search_cancel_stops_the_batches_and_answers_cancelled`; counts matches sent, asserts `< 1_000` (one engine batch is at most 200; a walk ignoring cancel sends its 100 000 cap); 5 s bound kept | mutation: cancel check without `break` (still answers Cancelled) -> FAILED "100000 matches sent after the cancel" in 0.19 s (the time bound alone passed); green 5/5 |
| 6 | minor: vr-search `elapsed` lower bound | fixed | `assert!(*elapsed > Duration::ZERO)` | mutation: `Done.elapsed = Duration::ZERO` -> FAILED "the search measured nothing"; green 5/5 |
| 7 | minor: vr-syntax drop bound vs parse time | fixed | source 20 MB with `max_bytes: u64::MAX`, `parse_timeout: 600 s`, so a drop that joined the parse costs the full parse | mutation: WorkerLink drop closes the channel without cancel and waits for the worker -> FAILED "drop never waits", test took 8.66 s (8x the 1 s bound); green 5/5 |
| 8 | minor: fs_read 3 GiB sparse read sends nothing | fixed | the sparse read's `got.data.is_empty()` asserted | mutation: one data chunk sent before returning TooLarge -> FAILED at fs_read.rs:666 "nothing sent before the size check" (the sparse assert, before the small one); green 5/5 |
| 9 | minor: backpressure and many_floods strict budgets unchecked | fixed | backpressure: `Budget { frame, write }`, `LOOSE` (2 s, 2 s) for the default tests, `STRICT` (250 ms, 5 ms) for 3 new `#[ignore]` tests sharing the bodies; many_floods: new `#[ignore]` `a_quiet_terminal_meets_the_strict_budget_beside_many_floods` (6 floods, echo < 500 ms, snapshot < 100 ms) | `--ignored --test-threads 1` once: 5 passed (resize longest 13.2 ms, selection call 198 us, write() 2.5 us, key 2.4 ms; 6 floods echo max 13.2 ms, snapshot 302 us); default tests 5/5 |
| 10 | minor: ssh_e2e `within_2_s` names | fixed | renamed `kill_9_of_vr_ide_tui_while_{asking,connected}_leaves_no_ssh_behind` (names passed to `kill_9_case` too); doc shortened | run once: 2 passed, gone in 29.3 ms and 29.5 ms |

### Commands (trimmed)
```
green.out (5 runs each, all exit 0):
ide-lib  test result: ok. 231 passed; 0 failed; 2 ignored; 1809 filtered out; ~8.5s
term     ok. 8 passed (backpressure, 3 ignored) / 1 passed (many_floods, 2 ignored) / 22 passed (pty)
git      ok. 12 passed; finished in 10.1s
server   ok. 21 passed (search) / 15 passed (fs_read)
search   ok. 14 passed; 1 ignored; 31 filtered out
syntax   ok. 27 passed; 5 ignored; ~45-54s
e2e      ok. 2 passed (kill_9_of_vr_ide_tui)
strict   ok. 3 passed (backpressure --ignored) / 2 passed (many_floods --ignored)
mutants.out: remote, store, stuck, gate, hangup, cancel, sparse, elapsed, drop: each 1 failed, exit 101
clippy -p vr-ide -p vr-term -p vr-git -p vr-server -p vr-search -p vr-syntax --all-targets -- -D warnings: exit 0
cargo fmt --all --check: exit 0
cargo check -p (same crates) --all-targets: exit 0, Finished `dev` profile in 9.77s (last command, no edit after it)
```

### Changed files (round 1)
crates/vr-ide/src/{git_tests.rs, remote_explorer_tests.rs, remote_file_tests.rs, remote_terminal_tests.rs, commands/search.rs (test module only), ssh_conn/store_tests.rs, ssh_conn/secret_store_tests.rs}; crates/vr-ide/tests/ssh_e2e.rs; crates/vr-term/tests/{pty.rs, backpressure.rs, many_floods.rs}; crates/vr-git/tests/worker.rs; crates/vr-server/tests/{search.rs, fs_read.rs}; crates/vr-search/src/project.rs (test module only); crates/vr-syntax/tests/highlight.rs. No product code and no new test-injection point.

### Self-review (round 1)
- Every changed bound stays below the slow path it guards: REMOTE_NO_WAIT 5 s vs 10 s deadlines; LOCK_WAIT exact; KILL_GRACE exact; 120 s caps above the 20 s / 30 s / 60 s bounds they serve; drop 1 s vs a full 20 MB parse (8.7 s measured with the mutation).
- REMOTE_NO_WAIT was 2 s before TD-1; 5 s leaves 2.5x that for a loaded host.
- Out of scope noticed: none new.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | round 1 changed only test code (16 files listed above); the earlier consolidation changed no code |
| BASE-4 | pass | ci-fast.log and check.log exit 0, tail in the Summary |
| BASE-5 | pass | cargo only through run-heavy.sh |
| BASE-11 | pass | no checkout, restore, stash or switch |
| BASE-14 | pass | every cargo run (build, 5x green, mutants, clippy, fmt, check) was a background task, output read once after its notification |
| BASE-18 | pass | no agents started |
| BASE-24 | pass | no git add or commit |
| BASE-25 | pass | profile `ci (fast)` run exactly as written, exit 0 |
| BASE-6 | pass | new comments at most 3 lines, state the trap (bound vs slow path); two long doc blocks shortened |
| BASE-37 | pass | each oracle fix has a product mutation that turns its test red (Findings table, r1/mutants.out) |
| BASE-38 | pass | `rustfmt --edition 2024` only on the 16 changed files; `cargo fmt --all --check` exit 0 |
| BASE-51 | pass | 9 product files copied to qa-artifacts/TD-1/r1/*.orig before mutation, restored with cp, cmp equal |
| BASE-54 | pass | target and logs under qa-artifacts/TD-1; folder kept until the leader says |
| COST-1 | pass | heavy commands through run-heavy.sh |
| COST-5 | pass | nothing left running |
| COST-8 | pass | Edit tool for code; perl -pi only for line-scoped bound swaps, the renames and the temporary mutations; one empty `python3` heredoc ran by mistake and wrote nothing |
| COST-26 | pass | related targets only (the changed test files and the stuck_job users), no workspace suite |
| USER-28 "gates always run --no-fail-fast; a regate runs only the failed test binaries plus the fix's related set (guard map included), full suite again only when shared code changed since the last full green run; developers run check after their last edit (no fix \"by reading\" after it); a task changing key, event or command routing is tagged shared-dispatch and runs its module tests per task even in batch mode." | pass | check ran after the last edit (no edit followed it) |
| USER-29 "no sleep-and-tail polls; heavy commands run in the background and the agent waits for the notification." | pass | heavy commands in the background, waited for the notification, no sleep polls |

n-a: BASE-7, BASE-8, BASE-17, BASE-28 (no commit or dependency change) · COST-16 (no handover)

DONE TD-1
