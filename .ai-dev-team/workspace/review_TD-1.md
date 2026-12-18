# Review TD-1 — deterministic timing tests (a0ebcdb5, base fa9dde23)

Tools available to this reviewer: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/git_tests.rs:35 (NO_WAIT = 20 s), used at remote_explorer_tests.rs:285, :686; remote_file_tests.rs:264, :434, :732, :738; remote_terminal_tests.rs:315; ssh_conn/store_tests.rs:1042. The bound is wider than the slow path it guards.
Scenario: `cut()` holds the link, but every vr-ide remote call carries its own deadline: `RemoteFs::new` uses `vr_remote::fs::CALL_DEADLINE` = 10 s (places.rs:593, remote/mod.rs:164), and pty start uses `START_DEADLINE` = 10 s. Suppose a regression makes the UI thread do one synchronous remote stat or listing before it queues the job, for example the empty-root check after `reload_all`. That call returns `Timeout` after about 10 s, then the job is queued, so `pending == 1` and `!missing` still hold, and 10 s < 20 s means the test passes with a 10 s UI freeze. The old 2 s bound caught this. The NO_WAIT doc says the hang lasts "until the test heals it", which is wrong for these fixtures. The store test has the same problem: it sets `with_wait(50ms)`, and if that override were ignored the call would take `LOCK_WAIT` = 2 s, which also passes under 20 s.
Fix: for the remote tests use a separate bound below the remote deadline, for example `vr_remote::fs::CALL_DEADLINE / 2` (it follows the constant). Or make the deadline injectable (as `write_fail_grace` is) and stretch it to 120 s in these fixtures. For store_tests use `< LOCK_WAIT`: the defect costs at least LOCK_WAIT, so the check is exact.

[major] crates/vr-term/tests/pty.rs:328-330 `hang_up_and_force_kill_signal_the_group_without_waiting`: the "does not wait" check was removed.
Scenario: a `hang_up` that sends SIGHUP and then waits up to KILL_GRACE for the child to exit (no kill) returns after 300 ms with the child still `Running`. The new `status() == Running` check and the existing `wait_exit(KILL_GRACE) == Running` check both pass. The test name promises "without waiting", but nothing measures it any more.
Fix: restore `t0.elapsed() < KILL_GRACE`. The bound equals the slow path, so a waiting `hang_up` always fails; this is the same pattern already accepted for askpass `READ_LIMIT` and `ACTIVATION_TIMEOUT`. The other option is an injectable kill grace that this test stretches to 60 s, with a check of `< 10 s`.

[minor] crates/vr-ide/src/commands/search.rs:2604 (`stuck_job` parks forever) and ssh_conn/secret_store_tests.rs:83 (`gate.recv()` with no cap). With these, a defect (shutdown, Esc or a store call that waits for the job or service) now hangs the test forever instead of failing it. Before, the 3 s and 900 ms holds turned the defect into a failed bound. Fix: hold on `recv_timeout(120 s)`, which is above every bound, so a defect still ends in a failed assertion.

[minor] crates/vr-git/tests/worker.rs:138 `queued_requests_for_the_same_target_are_superseded`: the reordered test hides a product behaviour, though a harmless one. In vr-git/src/worker.rs:440-449, a request drained into the same batch as a slow Head still runs after the Head, even when newer requests for its key arrived meanwhile. The old test hit this now and then (the flake). Impact: one stale line diff is computed after a slow git; no data is affected. Fix: record it as known (decision) or check the queue before each batched item. See the rule row "No product race hidden".

[minor] crates/vr-server/tests/search.rs:236 `search_cancel_returns_within_a_second`: the name says 1 s but the test asserts 5 s, and the time check cannot catch a walk that ignores cancel: the engine stops at 100 000 matches, which is well under 1 s for this fixture. Fix: add a structural oracle (count the `emit` calls; after the first one sets cancel there must be none) and rename the test.

[minor] crates/vr-search/src/project.rs:767: the lower bound on `elapsed` (from `first_at`) became an upper bound only, so a `Done.elapsed` of `Duration::ZERO` now passes. Fix: also assert `*elapsed > Duration::ZERO`.

[minor] crates/vr-syntax/tests/highlight.rs:1087: a drop that joined the parse costs about the 5 MB parse time (2.2 s measured under load in A-syntax.log, likely about 1 s on a quiet host), which is about 2 times the 1 s bound, not clearly above it. Fix: make the source big enough that a full parse takes well over 1 s (the parse is cancelled in the normal path, so this costs nothing when the code is correct).

[minor] crates/vr-server/tests/fs_read.rs:676: the comment covers only FIFO and device reads. For the 3 GiB sparse file, a read-before-size-check could finish under 10 s. Fix: assert that `got.data` is empty for the sparse read, as the test already does for "small".

[minor] crates/vr-term/tests/backpressure.rs:23 and many_floods.rs:18: the 250 ms frame budget that the old constant documented, and the 100 ms snapshot check, are no longer checked anywhere (the ignored bench checks echo only). Fix: add strict `#[ignore]` checks for both, like `more_floods_than_cores`.

[minor] crates/vr-ide/tests/ssh_e2e.rs:2290, :2300: the names say `within_2_s` but the bound is 20 s. Rename the tests (the measured time is printed).

## Per-test oracle verdicts (changed bounds)
- vr-remote session.rs `write_fail_grace` (product): defaults to `WRITE_FAIL_GRACE` = 1 s and is built only through `new()`. Behaviour unchanged. Agree.
- vr-server conn.rs `open_once_room`: retries `Busy`; a slot that leaks still fails at WAIT, and a Cancel of a refused stream is ignored (conn.rs:921). Agree.
- conn grace and saves_wait_idle: grace 60 s, bounds 15 s and 30 s. Agree.
- conn_save_wait_and_grace_share_one_deadline `< write_wait + grace`: exact, since waits that add up take at least the sum. Agree. This oracle is stronger.
- conn_slow_frame_handling 1.5 s window: the buggy loop drops right after the 3 s held frame, before the hang-up. The wall clock can only cause a false fail. Agree.
- tests/conn silence 3 s, upper bound `silence + 5 s`; eof `< GRACE/2` (30 s against 60 s). Agree.
- drop.rs `< 10 s` = the R6 deadline. Agree.
- fs_write stuck save `bound + 6 s` < LOCK_WAIT 10 s; no-save `< 5 s` (half of the 10 s wait); the reorder of the cut test removes a false fail. Agree.
- vr-server git: fake sleeps 60 s, bound 30 s. Agree.
- vr-server pty: LADDER_WAIT 20 s and SHUTDOWN_DEADLINE 10 s. Agree; an escaped wait that is never swept lives until the test ends. Note: the cancel ladder no longer has an upper bound under R6 (`took < SHUTDOWN_DEADLINE` would restore one).
- pty credit `< 2*WAIT`: a stall is caught by `paced_pastes`. Agree.
- search 5 s: see the minor finding above.
- watch PATIENCE 20 s; link test waits for `src/own` and then 600 ms; wire test uses cancel and retry. Agree.
- procs `TRACK_EVERY*15`: an entry that is never forgotten still fails. Agree.
- vr-remote fetch 20 s against the 30 s fake (and `gone()` is checked). Agree.
- vr-remote git silent-server 8 s against `timeout + RUN_GRACE` = 15 s; `< lim().timeout` against 15 s. Agree.
- vr-remote search 5 s and 8 s against `SEARCH_DEADLINE` 35 s. Agree.
- vr-remote pty ConnectionLost 8 s (stall 15 s or never); keys: total `< 10 s` against at least 12.5 s for a fixed 250 ms tick per key. Agree; the worst-key bound of 2 s guards nothing alone.
- vr-remote session: start 10 s, deadline 10 s, after-stall 2 s (against T = 30 s), send 10 s (against `send_timeout` 30 s), write-fail lag 10 s, helper close 20 s against a 60 s grace. Agree.
- reconnect `StretchedClock` x60: 20 s against 60 s. Agree; an injected clock.
- fs_conformance: fifo 5 s; pending 8 s (a hang still hangs); rescans wait for the event. Agree.
- vr-term leak 10 s against 30 s; drop 10 s against `sleep 100`; SIGHUP grace `+10 s`; input 10 s; alt_exit file gate; coalescing waits for the event. Agree. hang_up: disagree (major above).
- backpressure 2 s and many_floods 2 s: I agree only because the starvation they were added for (commit 923fef85) is unbounded and still caught; see the minor finding above.
- vr-git: hung children 60 s against bounds of 20 s or less; worker gates use `wait_started`; `requests_never_block` 5 s against a 10 s head. Agree.
- vr-syntax: `new` and `spans` 1 s, plus the structural `Parsing` status check. Agree. Drop: see the minor finding above. `spans_call_is_bounded…` stays at 1 s (normal path takes microseconds). Agree. `incremental <= full*3+500ms` (unchanged): both timings share the same load, and the defect costs orders of magnitude more. Agree.
- vr-git diff.rs Myers deadline (product, unchanged): an intended latency cap; the test inputs are tiny. Agree.
- vr-core `within_cap` 30 s; watch `< 5 s` (the promise is 1 s, and there is no poll fallback, so a lost event is never seen). Agree. vr-fs PATIENCE 10 s (AC-R6 is 2 s; exact path only, Rescan does not match). Agree. Neither checks latency within 5x any more.
- vr-search `within_cap` 30 s; forward_batches 30 s. Agree.
- vr-ide: secret_store gates (assertions are stronger, but see the hang note), unlock 2 s against quick 1 s (exact), `< ACTIVATION_TIMEOUT` (exact), askpass `< READ_LIMIT` (exact), remote_guard `< ANSWER` (its own fallback bound), app reload 10 s (no poll fallback), git hung 60 s against 20 s, folder_picker and workspace fifo (the gate or open never ends). Agree. Every remote_* test and store_tests: disagree (major above).

## Files read
Diff of a0ebcdb5 (all 47 files); vr-remote/src/session.rs, git.rs:25-200, fs.rs:48,593, pty.rs:40, search.rs:36-51, testkit.rs:110-170; vr-server/src/conn.rs:896-935,1233-2075, search.rs:300-371, limits.rs:9, fs_write.rs:41; vr-server/tests/search.rs, fs_write.rs:990-1050, fs_read.rs:640-680, pty.rs:650-680,915-950, watch.rs:36-135; vr-git/src/worker.rs:425-500, diff.rs:165-250; vr-git/tests/worker.rs; vr-term/src/terminal.rs:46-57,620-780; vr-term/tests/backpressure.rs, many_floods.rs, pty.rs:270-345; vr-syntax/tests/highlight.rs:1068-1100,1273-1310; vr-core/src/watch.rs:480-530; vr-fs/src/conformance.rs:25-170; vr-search/src/project.rs:715-800; vr-ide remote_file_tests.rs, remote_explorer_tests.rs, remote_terminal_tests.rs, store_tests.rs, askpass_tests.rs, secret_store_tests.rs, ssh_e2e.rs, remote_guard.rs (changed regions), ssh_conn/attempt.rs:30-45, store.rs:76, askpass.rs:49; qa-artifacts/TD-1/part-B.md, part-D.md, part-A.md and part-C.md (findings), A-syntax.log; decisions.md D-UX4-33; rule-violations.md:42.

## Rule check TD-1
| Rule | Result | Evidence |
|---|---|---|
| Test oracles are not weakened | fail (major) | git_tests.rs:35 NO_WAIT (20 s) is above the 10 s remote deadlines and LOCK_WAIT; vr-term pty.rs:330 lost its "without waiting" check; minors: highlight.rs:1087, project.rs:767, search.rs:236, fs_read.rs:676 |
| Product changes are behaviour-neutral | pass | session.rs:85 `write_fail_grace: WRITE_FAIL_GRACE` (1 s), built only via `new()`; every other src hunk is inside `#[cfg(test)]` modules; vr-fs conformance.rs PATIENCE is a test-kit constant |
| No product race hidden | fail (minor) | worker.rs:138 reorder skips the batch-join case (vr-git/src/worker.rs:440-449); no others found (conn `open_once_room` covers an async slot release that is already accepted) |
| BASE-18 | fail (process slip, not code) | rule-violations.md:42: the developer spawned 4 sub-agents; recorded, nothing to fix in the diff |

CHANGES_REQUESTED

---

# Re-review TD-1, fix round 1 (05c5f9ba)

Scope: only `git show HEAD` (16 files, all test code). The other src files that differ from a0ebcdb5 (app.rs, find.rs, ui/mod.rs) come from the master merge 9a2d8a46, not from this round. The HEAD src hunks in commands/search.rs and vr-search project.rs sit inside `#[cfg(test)]` modules. The worktree is clean.

## Earlier findings
- Major 1 (fixed): `REMOTE_NO_WAIT` = min(CALL_DEADLINE, START_DEADLINE)/2 = 5 s. It is computed from the constants, so it follows them, and it is used at all 7 hung-link sites. The mutation log `remote` fails after 10.3 s. store_tests uses `< LOCK_WAIT`, which is exact (mutation log `store` fails at 2.00 s).
- remote_file_tests.rs:347, the FIFO test, keeps `NO_WAIT`: I agree. The link is not cut there. A server that blocked on the FIFO would answer with a timeout at CALL_DEADLINE, and the notice text check (`not a regular file`) catches that whatever the time bound.
- Major 2 (fixed): vr-term pty.rs:328-333 `took < KILL_GRACE` is back; a waiting `hang_up` takes at least the grace (mutation log `hangup` fails).
- Minors, all fixed:
  - `STUCK_FOR` and `HOLD_CAP` are 120 s, so the defect now fails instead of hanging (mutation logs `stuck` and `gate` fail at 120 s).
  - The batch-join case is pinned as known behaviour (D-UX4-36, worker.rs:168-205). The new test is deterministic: `wait_started(2)` proves the batch was drained before `newest` is asked. It could only fail falsely, if the test thread stalled 5 s or more between three non-blocking calls.
  - Search cancel counts the matches sent, `< 1000`; the engine batch is at most 200 (`MAX_BATCH`), and a handler that ignored cancel would send up to 100 000. The test is renamed.
  - `elapsed > 0` is asserted.
  - The highlight source is 20 MB with `max_bytes` and `parse_timeout` raised, so a joined parse is far above 1 s (mutation log `drop` fails at 8.7 s).
  - The sparse read asserts that no data was sent.
  - STRICT `#[ignore]` budgets are added: 250 ms per frame and 5 ms per write in backpressure (3 tests); 500 ms echo and 100 ms snapshot in many_floods.
  - The ssh_e2e tests are renamed `..._leaves_no_ssh_behind`.

## New findings
None.

## Files read
`git show HEAD` (05c5f9ba, all 16 files); remote_file_tests.rs:333-355; vr-search project.rs:22-24 (MAX_BATCH); vr-server search.rs:487-502; vr-term backpressure.rs:35-37,95,145,185; qa-artifacts/TD-1/r1/mutants.out and green.out (tails); `git diff a0ebcdb5 HEAD --stat` limited to src.

## Rule check TD-1 (fix round 1)
| Rule | Result | Evidence |
|---|---|---|
| Test oracles are not weakened | pass | git_tests.rs REMOTE_NO_WAIT (5 s, below the 10 s deadlines); store_tests `< LOCK_WAIT`; vr-term pty.rs `< KILL_GRACE`; search `sent < 1000`; project.rs `elapsed > 0`; highlight 20 MB; fs_read sparse with no data; STRICT ignored budgets; mutation logs r1/mutants.out all fail as they should |
| Product changes are behaviour-neutral | pass | HEAD touches no product code; `write_fail_grace` still defaults to 1 s (session.rs:85, unchanged) |
| No product race hidden | pass | the batch-join behaviour is now pinned by a test and recorded as D-UX4-36 |
| BASE-18 | fail (process slip, not code) | rule-violations.md:42 (already recorded; nothing in the diff) |

APPROVED
