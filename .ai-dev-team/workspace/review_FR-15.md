# Review FR-15 (R30-F1: cut save leaves a temp on the host)

Scope: `git -C .claude/worktrees/fr15 show HEAD` (9aea3f0). Skills: code-review-checklist, security-review-checklist.
Ran (allowed): `run-heavy.sh cargo test -p vr-server --test fs_write` → 31 passed, 0 failed (0.66 s).

## Files read
- crates/vr-server/src/conn.rs — read (diff, plus `serve_with`, `cancel_streams`, `on_input`, `on_req`, `InputRule`)
- crates/vr-server/src/limits.rs — read
- crates/vr-server/tests/drop.rs — read
- crates/vr-server/tests/fs_write.rs — read
- crates/vr-remote/tests/e2e_drop.rs — read
- Callees followed: crates/vr-server/src/fs_write.rs `write`, `receive`, `Temp`, `DirLock`, `commit`; crates/vr-remote/src/session.rs `shutdown`

## Answers to the brief
- **SEC-R14 / AC-R4**: met. Cut before End: `cancel_streams` sets the flag and drops the sender. `receive` drains the queued Data, sees `Disconnected` and returns `Cancelled`. Then `Temp::drop` unlinks the temp before `SaveRunning` drops, and `serve` returns only after that. Cut past End: the stream is not cancelled and the rename runs before exit. Real-binary tests in drop.rs plus the un-ignored e2e cover both cases.
- **Counter leak / panic**: no leak found. `_save` is a local of the spawned closure, so it drops when the handler returns or unwinds (no `panic = "abort"` in any Cargo.toml). If spawn fails, the closure is dropped along with the guard. `saturating_sub` with `notify_all` at 0 is correct.
- **Deadlock with the folder lock**: none. `wait_idle` runs on the loop thread, which holds no flock and no lock that a save needs. A save's `out.finish` after close does not block on the loop.
- **Shutdown 10 s deadline**: unchanged. The answer is flushed (`flush_and_close`) before `wait_idle`.
- **Exit time without a save**: unchanged. `wait_timeout_while` checks the predicate first and returns at once when the count is 0 (unit test plus `fs_write_exit_without_a_save_does_not_wait`).
- **Dropping the sender loses no queued frames**: std mpsc delivers every buffered item before it reports `Disconnected`. On the drop path, a Write that has End queued is `write_ended()` and is not touched. On Shutdown every stream is cancelled anyway, and `commit` refuses on the flag. This shutdown behaviour existed before this task.
- **Log line**: `log.event("saves_left", 0, n)` holds only a count. No path and no content (SEC-R26).
- **Rewritten test**: acceptable, and the oracle is stronger: "landed and no temp at the moment `serve` returns" replaces "eventually landed". The old property, that a save past End survives after `serve` returns, is kept by `fs_write_exit_waits_for_a_stuck_save_only_up_to_the_bound`, which releases the lock after `serve` returned and asserts that the save lands. One small gap, see F2.
- **Out-of-scope note (2 × LOCK_WAIT)**: the note overstates the problem. A save cut before End is cancelled. If it is still in the first lock wait when the bound hits, it is killed before its temp exists. Otherwise it unlinks its temp once `receive` sees `Disconnected`. A save cut past End has only the commit lock wait left. That wait can run past `WRITE_WAIT` only by the time of an `fsync` that was still running at the cut. If the bound hits there, the original is intact, the client was cut and replays the save (SEC-R15), and `sweep_stale` removes the orphan temp on the next save of that file. Severity: low. No data loss and no exposure (the temp is 0600). **No row needed.** At most, add it to the R30 follow-ups list.

## Findings
[minor] crates/vr-server/src/conn.rs:1850-1854 — the new unit test went in between the doc comment of `conn_slow_frame_handling_is_not_client_silence` and that function.
Scenario: the comment "A frame whose handling takes longer than `silence`…" now documents `conn_saves_wait_idle_…`, and the slow-frame test has no comment.
Fix: move the new test above line 1850, or below `conn_slow_frame_handling_is_not_client_silence`.

[minor] crates/vr-server/tests/fs_write.rs:965-988 — the rewritten test never checks that the save was still pending when the cut came. The 300 ms unlock timer starts before `c.cut()`, not "300 ms into the exit wait".
Scenario: on a slow runner, the cut can reach `cancel_streams` after the timer has fired. The save then lands before the cut and the test passes without testing a running save. In the normal case it still fails without the fix: serve returns at once and the file is `original`.
Fix: assert `fs::read(&p) == b"original"` right before `c.cut()`, as the bound test does after its cut.

[minor / low] crates/vr-server/src/conn.rs:715 — on the drop path, `wait_idle` and `wait_grace` run one after the other.
Scenario: a stuck save and a live PTY → exit takes up to `write_wait + grace` (70 s) instead of `grace`. No spec bound is broken; this only adds up to 10 s on a rare path.
Fix (optional): wait on one shared deadline, `max(write_wait, grace)`, or start the grace clock before `wait_idle`. Separately and optionally, `DirLock::take` (fs_write.rs:509) could stop waiting once the stream is cancelled. A save cut before End while it waits for the first lock then would not hold the exit for up to 10 s for nothing.

No blocker or major findings. Reuse: the Condvar counter is justified. `wait_grace` polls in 1 s steps, and `prune` uses strong_count. `temps` and `hold_dir_lock` were copied into drop.rs as small private test helpers (minor duplication, accepted).

## Rule check FR-15
| Rule | Result | Evidence |
|---|---|---|
| SEC-R14 | pass | conn.rs:715 (wait before exit), cancel_streams:837-847, fs_write `receive`:363 → `Temp::drop`; drop.rs `drop_cut_before_end_…` ×10 and `drop_cut_after_end_completes_…`; fs_write 31/31 rerun by the reviewer |
| AC-R4 (no temp left) | pass | e2e `e2e_drop_cut_before_end_leaves_no_temp` un-ignored. Logs in the dev notes: 10/10 on the fixed helper, 3/3 red on the r30 helper |
| SEC-R26 (log content) | pass | `saves_left` carries only a count |
| BASE-1 | pass | 5 files, all in scope |
| BASE-2 | pass | wire unchanged. `ServeOptions.write_wait` has a default, and the Debug impl gets the field |
| BASE-3 | pass | red evidence before the fix in the notes (step 3) and in the e2e old-helper control |
| BASE-4 | pass | real trimmed output in the notes |
| BASE-6 | pass | comments explain why, with no bug history |
| BASE-9 | pass | the bound stops a client from keeping the helper alive through a stuck save |
| BASE-10 | pass | related suites and both whole-crate runs listed |
| BASE-16 | pass | Reuse table present, and the choices hold |
| BASE-20 | pass | the replaced test keeps its name and intent (see F2) |
| BASE-22 | pass | names follow neighbours (`WRITE_WAIT` next to `FLUSH_WAIT`, `fs_write_…`, `drop_…`) |
| BASE-23 | pass | every exit path tested: drop before End, drop past End, Shutdown, stuck save, no save |
| BASE-37 / BASE-46 | pass | replayed on the built musl helper (e2e) |
| BASE-50 | pass | reviewer was read-only; one allowed test run |

APPROVED

## Quick pass re-check
Scope: `git diff HEAD` in the fr15 worktree (conn.rs, tests/fs_write.rs), uncommitted on top of 9aea3f0. Files read: both, read.
- F1 fixed: `conn_saves_wait_idle_…` now sits above the doc comment, and the comment is back on `conn_slow_frame_handling_is_not_client_silence`.
- F2 fixed: fs_write.rs asserts `original` right before `c.cut()`, so the test now proves the save was still pending at the cut.
- F3 fixed: `wait_saves_then_grace` (conn.rs) measures both waits from one start instant and passes `grace.saturating_sub(elapsed)` to `wait_grace`.
  - The exit now ends at max(write_wait, grace).
  - A remaining grace of zero gives the same behaviour as a configured `grace = 0`: no wait, then cleanup.
  - Children still get at least `grace` of wall time from the drop.
  - The Shutdown path and the no-save path are unchanged (`wait_idle` returns at once).
  - `conn_save_wait_and_grace_share_one_deadline` covers both orders (600/400 and 400/600 ms). The dev notes record a red mutation run ("waits added up: 1.0 s").
- Nothing new opened. The `DirLock::take` suggestion was optional and left as it was, which keeps SEC-R14's "past End completes".
- Rule check rows unchanged (all pass). The dev notes give evidence for whole vr-server, the rebuilt helper, e2e ×5 and the guard.

APPROVED

## Re-review fix round 1
Scope: `git show f6e6151` (worktree fr15), one line plus a comment in `cut_before_end`, crates/vr-remote/tests/e2e_drop.rs. Files read: e2e_drop.rs (whole `cut_before_end`), `Temp::create` in crates/vr-server/src/fs_write.rs, dev notes "Fix round 1". Logs not re-run, as agreed.

1. Criterion not weakened.
   - The threshold is only a "the save has started" gate. What proves the criterion is unchanged: the relay is STOPped after the gate, so the helper gets only what is already in its pipe, then `w.temps()` must become non-empty (the temp exists mid-save), the save must fail, the old file and its inode must be unchanged, and with `check_temp` no temp remains.
   - The save cannot finish at 32 KiB: the doc is 6 MiB (`"x".repeat(6 << 20)`) and the relay is stopped right after the gate, so at most about 64 KiB plus one read ever passes. The `End` frame cannot arrive.
   - The save cannot be "not yet writing": the temp assertion comes after the CONT and is independent of the threshold. If the helper had not created the temp, the test fails after T. The temp is created with `O_EXCL` in `Temp::create` while the save is in progress, and before `End`.
   - Lowering the gate can only let the relay stop earlier. That makes the helper see fewer bytes, which is the intended cut. At worst the temp assertion fails (a false red), never a false green.
2. Pipe reasoning holds. The pipe to a stopped helper is 64 KiB (the Linux default), so a relay can pass at most that much plus one pending read. A threshold equal to the capacity is therefore reachable only with a 0-byte margin: 65668 is 132 over 65536, and a few unread bytes in the pipe at the STOP can push the ceiling below the threshold. The logs (fr1-load-probe: only r0+65668 or r0+127117 after the STOP) and the 10x plus whole-run passes are consistent with this. The comment states it. 32 KiB leaves a margin of about 32 KiB. The relay having read 32 KiB means the `Write` frame and the start of the first Data are past it.
3. Minor, no action: the comment says the first Data is "past the relay", but a 64 KiB Data frame is only partly past it at 32 KiB. This is harmless, since the helper's temp creation does not wait for the whole frame and the later temp assertion covers it.

## Rule check FR-15 fix1
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | one test file, one line plus a comment; no helper or product code changed (dist unchanged) |
| BASE-2 | pass | no wire or API change; the test's assertions (temp present, save fails, old file and inode intact, no temp left) are untouched |
| BASE-9 | pass | the temp-cleanup-on-cut property is still asserted end to end; the bound on a stuck save is unaffected |

APPROVED
