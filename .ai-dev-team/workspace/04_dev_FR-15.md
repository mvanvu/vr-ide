# FR-15 Fix (R30-F1): a save cut before End can leave .<name>.vr-tmp.<hex> on the host
Worktree: .claude/worktrees/fr15 (branch fr15-task from ed3f5d5). Side: be (vr-server).

## Progress
- step 1: notes created; reading conn.rs, fs_write.rs, e2e_drop.rs.
- step 2: read conn.rs serve_with/cancel_streams, fs_write.rs write/receive/commit, tests/fs_write.rs harness; root cause: serve_with returns (main exits) without waiting for Write handler threads; same on Shutdown and on a cut past End (rename may be killed). Originals copied to qa-artifacts/FR-15/.
- step 3: red: drop_cut_before_end_leaves_no_temp_after_the_helper_exits, drop_shutdown_before_end_…, drop_cut_after_end_completes_the_save_before_the_helper_exits FAILED (temp left after exit / not landed); fs_write_cut_after_end_lands_before_serve_returns and fs_write_exit_waits_for_a_stuck_save_only_up_to_the_bound FAILED. In-process cut/shutdown-before-End tests pass even unfixed (the worker wins the race inside one process) — kept as regression, the real-process tests carry the red proof.
- step 4: fix in conn.rs (Saves counter + wait_idle bounded by ServeOptions.write_wait = limits::WRITE_WAIT 10 s; cancel_streams drops a cancelled Write's input sender); 8 new vr-server tests green; e2e test un-ignored; dist/server copied from r30 worktree; musl build started in background.
- step 5: first whole vr-server run failed to compile (lib test conn_slow_frame… builds Conn by hand; added saves field) + unit test conn_saves_wait_idle_…; conn_ lib tests 23/23 ok. Whole vr-server rerun started.
- step 6: whole vr-server: all green except fs_write_cut_after_end_completes_the_save_waiting_for_the_lock (held the lock past LOCK_WAIT=10 s while cut() now waits; the save rightly gave up Busy). Replaced it by my test under the same name (unlock 300 ms into the exit wait; asserts the save landed when serve returned). fs_write 31/31, drop 6/6. Musl build exit 0 (check passed). e2e x10 green with the fixed helper; with the r30 helper 3/3 FAILED 'temp removed: [.a.txt.vr-tmp.…]' (dist swapped and restored, diff -r clean). vr-remote whole started.
- step 7: rustfmt on the 5 changed files only; notes table; guard last (below).

## Root cause
`main` exits the process as soon as `vr_server::serve` returns, which kills every handler thread. `serve_with` returned right after `wait_grace` (at once when no PTY lives) without waiting for Write handlers: a save cut before End was still in `fs_write::receive` (100 ms poll of its cancel flag) holding its `Temp`, so `.a.txt.vr-tmp.<hex>` stayed. The same hole existed for `Shutdown` during an upload and for a save cut past End (its rename could be killed, against SEC-R14 "completes").

## Fix (crates/vr-server/src/conn.rs, limits.rs)
- `Saves` (Mutex<usize> + Condvar): `Conn::start` takes a `SaveRunning` guard for every `Request::Write` handler thread; the guard is dropped after the handler returns (so after the temp is unlinked or renamed), or with the closure if the thread never starts.
- `Saves::wait_idle(bound)`: `Condvar::wait_timeout_while`, returns at once when no save runs (no change to exit time without a save); logs `saves_left` with a count only when the bound is hit.
- Drop path: cancel → close → stop_reading → `wait_idle(write_wait)` → `wait_grace` → cleanup.
- Shutdown path: cancel → cleanup → answer → flush → `wait_idle(write_wait)` (after the answer, so a stuck save never pushes the answer past the client's 10 s Shutdown deadline).
- `cancel_streams` also drops a cancelled Write's input sender: the worker sees `Disconnected` at once instead of at its next 100 ms poll (queued frames, End included, still arrive first).
- Bound: `ServeOptions.write_wait`, default `limits::WRITE_WAIT` = 10 s (= fs_write `LOCK_WAIT`). A save stuck past it (hung disk, foreign folder lock) is left; its temp is swept by the next save of that file (`sweep_stale`, unchanged).

## Files changed
- crates/vr-server/src/conn.rs — Saves/SaveRunning, write_wait option, waits in both exit paths, sender drop in cancel_streams, unit test `conn_saves_wait_idle_returns_when_the_last_save_ends_or_at_the_bound`; lib test `conn_slow_frame…` gets the new field.
- crates/vr-server/src/limits.rs — `WRITE_WAIT`.
- crates/vr-server/tests/drop.rs — real-binary tests: `drop_cut_before_end_leaves_no_temp_after_the_helper_exits` (10 rounds), `drop_shutdown_before_end_leaves_no_temp_after_the_helper_exits` (5 rounds), `drop_cut_after_end_completes_the_save_before_the_helper_exits`; helpers `workspace_file`, `begin_save`, `temps`, `wait_until`, `hold_dir_lock`; field `_tmp` → `tmp`.
- crates/vr-server/tests/fs_write.rs — `Client::start_with`; `fs_write_cut_before_end_leaves_no_temp_once_serve_returns`, `fs_write_shutdown_before_end_leaves_no_temp_once_serve_returns`, `fs_write_exit_waits_for_a_stuck_save_only_up_to_the_bound`, `fs_write_exit_without_a_save_does_not_wait`; `fs_write_cut_after_end_completes_the_save_waiting_for_the_lock` rewritten (see deviations).
- crates/vr-remote/tests/e2e_drop.rs — `e2e_drop_cut_before_end_leaves_no_temp` un-ignored, doc updated.
- dist/server/ (git-ignored): copied from the r30 worktree, then rebuilt by scripts/build-server.sh.

## Commands + results (logs in qa-artifacts/FR-15/)
- Red before the fix (`cargo test -p vr-server --test drop --test fs_write -- …`): drop_cut_before_end… FAILED "temp left after exit"; drop_shutdown_before_end… FAILED "temp left after exit"; drop_cut_after_end… FAILED "landed" (file still `original`); fs_write_cut_after_end_lands… FAILED "the save completed before exit"; bound test FAILED. Green after: 3/3 + 5/5.
- `run-heavy.sh scripts/build-server.sh` (build-server.log): both triples "static, stripped", "build-server: check passed", exit=0.
- e2e ×10, fixed helper (e2e-x10.log): `VR_REMOTE_E2E_REQUIRE=1 cargo test -p vr-remote --test e2e_drop -- --exact e2e_drop_cut_before_end_leaves_no_temp` → run 1..10 "1 passed", exit=0 each (each run = 3 cuts, 30 in all).
- e2e red control, r30 helper swapped into dist/ (e2e-old-helper.log): 3/3 FAILED `temp removed: [".a.txt.vr-tmp.…"]`; dist restored from qa-artifacts/FR-15/dist-fixed, `diff -r` clean → RESTORED.
- Whole vr-server via run-heavy (vr-server-whole.log): lib 64, conn 29, drop 6, fs_read 19, fs_write 31 + 1 FAILED (old `…waiting_for_the_lock`, see deviations), git 18, pty 13, roots_e2e 5, search 15, watch 13. After the rewrite: `cargo test -p vr-server --test fs_write --test drop` → 31 passed, 6 passed.
- Whole vr-remote via run-heavy, `VR_REMOTE_E2E_REQUIRE=1` (vr-remote-whole.log): lib 70, e2e_drop 9 (0 ignored), e2e_install 9, e2e_sshd 1, fetch 21, fs_conformance 51, git 17, install 30, pty 16, reconnect 19, search 18, session 50, testkit 6; exit=0.

## Deviations
- `fs_write_cut_after_end_completes_the_save_waiting_for_the_lock` held the folder lock until `serve` had returned. `serve` now waits for the save, and the save gives up with Busy after `LOCK_WAIT` (10 s, unchanged) — the test then timed out. Rewritten under the same name: the lock is released 300 ms into the exit wait, and the test asserts the save landed and no temp is left at the moment `serve` returns (stronger than the old eventual check).
- The in-process cut/shutdown-before-End tests in fs_write.rs pass even without the fix (in one process the worker wins the race once the loop drops its senders); they stay as regression tests, and the real-binary tests in drop.rs carry the red proof.

## New states
- Exit wait for running saves: quit/Shutdown → answer first, then ≤ write_wait; drop → ≤ write_wait before the grace; a save that never returns (hung NFS, held flock) → exit after the bound, temp swept later (test `fs_write_exit_waits_for_a_stuck_save_only_up_to_the_bound`); no save → no wait (`fs_write_exit_without_a_save_does_not_wait`, unit test); concurrent saves → counter, notify on last (unit test); thread spawn failure → guard dropped with the closure.

## Security (SEC-R14, AC-R4)
- No user file touched by a cut before End: old content asserted in every new test; cut past End completes before exit (SEC-R14 now holds at process level, not only in-process).
- The bound keeps a client from holding the helper alive indefinitely via a stuck save. Log line `saves_left` carries a count only (no path, no content; SEC-R26).

## Out of scope noticed
- With the folder lock held by another helper, a save can wait up to 2 × LOCK_WAIT (temp lock + commit lock), longer than WRITE_WAIT; a save killed in the second wait leaves its temp until the next save sweeps it. Not changed (bound chosen to keep exit time short).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| wait for handler threads | conn.rs (`prune` strong_count, `wait_grace`) | new Condvar counter: strong_count needs polling; `wait_grace` polls 1 s steps |
| real-helper harness | crates/vr-server/tests/drop.rs `Helper` | extended (workspace_file, begin_save) |
| temp scan / dir lock | tests/fs_write.rs `temps`, `hold_dir_lock` | private to that file; same small helpers copied into drop.rs |
| e2e harness | crates/vr-remote/tests/common | reused unchanged |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| SEC-R14 | pass | cut before End: temp gone and old content kept when the helper exits (drop_cut_before_end_leaves_no_temp_after_the_helper_exits ×10, e2e_drop_cut_before_end_leaves_no_temp ×10); cut past End completes before exit (drop_cut_after_end_completes_the_save_before_the_helper_exits) |
| AC-R4 | pass | no temp left: e2e un-ignored, 10/10 green on the built helper, 3/3 red on the r30 helper (e2e-old-helper.log) |
| BASE-1 | pass | only the 5 files listed + git-ignored dist/; out-of-scope item in notes |
| BASE-2 | pass | wire contract unchanged; ServeOptions gains a defaulted field, every caller uses `..Default` |
| BASE-3 | pass | reproduced first: real-binary tests red before the fix (step 3), e2e red on the old helper |
| BASE-4 | pass | trimmed real output in Commands + results |
| BASE-5 | pass | build and whole runs via run-heavy.sh in background tasks |
| BASE-6 | pass | comments explain why (exit kills threads, answer before wait), no bug history |
| BASE-7 | pass | no commit |
| BASE-8 | n-a | no dependency added |
| BASE-9 | pass | no new input; the bound limits how long a client-started save can hold the helper |
| BASE-10 | pass | related: fs_write, drop, conn lib tests; whole vr-server and vr-remote once each as briefed |
| BASE-11 | pass | no checkout/stash/reset; dist swap undone with cp + diff -r |
| BASE-12 | pass | writes only in the fr15 worktree and $TEAM_WS |
| BASE-13 | pass | nothing deleted except my own dist copy during the swap (restored) |
| BASE-14 | pass | build, whole runs and e2e loop as background tasks; turn ended; no waiting loops |
| BASE-15 | pass | nothing killed; no pkill/killall |
| BASE-16 | pass | ## Reuse table |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | notes created first, progress steps 1-7 |
| BASE-20 | pass | removed only the old test body, replaced under the same name; names searched (`grep -rn` in crates and notes) |
| BASE-21 | pass | no secrets in output |
| BASE-22 | pass | new names follow neighbours (`fs_write_…`, `drop_…`, `conn_…`, `WRITE_WAIT` beside `FLUSH_WAIT`) |
| BASE-23 | pass | each exit path tested: drop before End, drop past End, Shutdown, stuck save, no save |
| BASE-24 | pass | no git add/commit |
| BASE-25 | pass | guard as written, run last (step 8) |
| BASE-26 | n-a | no rewrite |
| BASE-27 | n-a | no database |
| BASE-28 | n-a | no third-party code |
| BASE-29 | n-a | no browser |
| BASE-30 | n-a | no browser checks |
| BASE-31 | n-a | no containers |
| BASE-32 | pass | plan decisions kept: SEC-R14 past-End completion, D32 grace order unchanged |
| BASE-33 | n-a | no other system |
| BASE-34 | n-a | no blocked step, no unofficial endpoint |
| BASE-35 | n-a | no screen |
| BASE-36 | n-a | no scope change |
| BASE-37 | pass | the defect was replayed on the real built helper (e2e) before and after the fix |
| BASE-38 | pass | rustfmt only on the 5 changed files; guard's fmt is check-only |
| BASE-39 | n-a | no schema |
| BASE-40 | n-a | no outward writes |
| BASE-41 | n-a | no credentials |
| BASE-42 | n-a | no runner setting changed |
| BASE-43 | n-a | no access rule |
| BASE-44 | n-a | no fake adapter |
| BASE-45 | pass | AC-R4 / AC-R14 rows above with test names |
| BASE-46 | pass | runtime evidence: built musl helper in e2e, logs in qa-artifacts/FR-15 |
| BASE-47 | n-a | no computed value fixed |
| BASE-48 | n-a | no machine state reported |
| BASE-49 | pass | no --help probing; flags from known usage |
| BASE-50 | n-a | developer, not verifier |
| BASE-51 | pass | originals copied to qa-artifacts/FR-15 first; dist swap restored from dist-fixed, `diff -r` clean ("RESTORED") |
| COST-1 | pass | heavy work via run-heavy.sh |
| COST-2 | pass | only the related and briefed runs |
| COST-3 | pass | no sleep/pgrep polling; background notifications |
| COST-4 | pass | one whole run per crate (vr-server rerun only for the changed test files) |
| COST-5 | pass | no server or browser left; helpers started by tests exit in-test |
| COST-6 | n-a | no UI sweep |
| COST-7 | n-a | no API/DOM read |
| COST-8 | pass | Edit tool and perl -pi; no python heredocs |
| COST-9 | pass | nothing left running: all background tasks finished |
| COST-10 | pass | `grep -rl` of conn.rs/limits/ServeOptions: vr-remote callers compiled and ran in the whole vr-remote run |
| COST-11 | pass | e2e: only the one changed spec looped ×10, plus the briefed whole vr-remote run |
| COST-12 | n-a | leader rule |
| COST-13 | pass | logs in $TEAM_WS/qa-artifacts/FR-15; nothing in /tmp or $TEAM_TOOLS |
| COST-14 | n-a | no CI wait |
| COST-15 | n-a | no goldens |
| COST-16 | pass | full outputs in log files; only summary lines read |
| COST-17 | n-a | no images |
| COST-18 | n-a | no environment failures |
| COST-19 | n-a | qc rule |
| COST-20 | n-a | qc rule |
| COST-21 | n-a | qc rule |
| COST-22 | n-a | leader rule |
- step 8: guard as written, last: `cargo fmt --all --check && run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → Finished, guard exit=0 (qa-artifacts/FR-15/guard.log). Nothing left running.

## Quick pass
Findings from review_FR-15.md (on top of 9aea3f0, no commit).
- qp step 1: read the review; copied conn.rs and fs_write.rs to qa-artifacts/FR-15/*.qp-orig.
- qp step 2: (1) moved `conn_saves_wait_idle_…` above the doc comment, which sits on `conn_slow_frame_handling_is_not_client_silence` again. (2) fs_write_cut_after_end_completes_the_save_waiting_for_the_lock asserts `original` right before `c.cut()`; comment says the unlock comes 300 ms from there. (3) chose one shared deadline: new `wait_saves_then_grace` (conn.rs) measures both waits from the same instant, so a drop ends at max(write_wait, grace) — 60 s, not 70 s. `DirLock::take` unchanged, so a save past End still completes (SEC-R14). New unit test `conn_save_wait_and_grace_share_one_deadline` (600/400 and 400/600 ms → 600 ≤ took < 900 ms). Red proof: mutation back to the sequential sum → FAILED "waits added up: 1.000150096s"; restored from conn.rs.qp-fixed, cmp → RESTORED. conn_ lib 24/24, the rewritten fs_write test green.
- qp step 3: whole vr-server via run-heavy (vr-server-whole-qp.log): lib 65, conn 29, drop 6, fs_read 19, fs_write 31, git 18, pty 13, roots_e2e 5, search 15, watch 13; exit=0. conn.rs behaviour changed, so I rebuilt the musl helper (build-server-qp.log): "check passed", exit=0. e2e cut test ×5 (e2e-x5-qp.log): runs 1-5 ok, exit=0 each.
- qp step 4: guard as written, last (guard-qp.log); result in the hand-off.
- Rule compliance: the rows above still hold. BASE-51 also covers the quick-pass mutation, restored with cmp.

## Fix round 1 (post-merge)
- fr1 step 1: branch now 96b42de (master + FR-14 merged in); dist built 11:57 from it. FR-14's client change (session.rs push_data/take_input_credit) applies only to PtyOpen streams, not to Write. Reproducing alone first.
- fr1 step 2: not reproduced in these runs: alone 5/5 (fr1-alone.log); whole e2e_drop target 5/5 (fr1-e2edrop-whole.log); the leader's exact command `cargo test --no-fail-fast -p vr-server -p vr-remote` via run-heavy, twice, both exit 0 (fr1-whole-1/2.log); 24 busy loops on 8 cores 5/5 (fr1-load-24.log, tests 3-10x slower).
- fr1 step 3: probe on a copy (qa-artifacts/FR-15/e2e_drop.rs.fr1-orig kept, eprintln of the wait): unloaded, the 64 KiB condition is met after 1.1-1.4 s (debug-mode to_bytes + sha256 of 6 MiB). But the relay read only r0+65668 bytes in 3 of 4 cuts: 132 bytes over the 65536 threshold. With the helper stopped, the relay can read only what fits in the 64 KiB FIFO to the stopped helper (minus anything the helper had not read yet) plus one pending read. So the threshold equals the pipe capacity, and it fails whenever the FIFO holds a few unread bytes at the STOP or the chunks split another way. Running a probe under load.
- fr1 step 4: same probe under 24 busy loops, 3 runs (fr1-load-probe.log): reads after the STOP are always r0+65668 or r0+127117, never more. With no load the wait takes 1.1-1.4 s; under load 2.4-3.6 s, far below T = 20 s. So time is not the problem. The margin is: 132 bytes in about half the cuts. Every passing run lands on one of these two values. If the FIFO still holds ≥ 133 unread bytes at the STOP (a Ping or an answer the helper has not read yet, more likely when the host is busy), the relay can never reach r0+64 KiB, and the wait fails after T, exactly as the leader saw.
- Verdict: (b)+(c). The test assumption was unsound from R30 on (threshold = pipe capacity), and load triggers it. It is not an FR-14 interaction: FR-14's client credit applies only to PtyOpen streams (session.rs `push_data(pty)`), the Write path and the relay are unchanged, and the read counts are the same with FR-14 in.
- Fix (test only, crates/vr-remote/tests/e2e_drop.rs `cut_before_end`): the threshold is now r0 + 32 KiB (half the pipe), with a comment explaining why. What the test checks is unchanged: the relay is stopped, then the helper must create the temp (`the helper started writing (temp file present) before the cut`), the save fails, the old file and inode stay, and with check_temp no temp is left. The probe copy was restored from e2e_drop.rs.fr1-orig before the edit (cmp → RESTORED). No helper code changed, so no rebuild (dist 11:57 = merged tree).
- fr1 step 5: e2e cut tests ×10 (fr1-e2e-x10.log): both `e2e_drop_cut_before_end_keeps_the_old_file` and `…_leaves_no_temp` ok in all 10 runs. Whole run, `VR_REMOTE_E2E_REQUIRE=1 run-heavy.sh cargo test --no-fail-fast -p vr-server -p vr-remote` (fr1-whole-final.log): vr-remote 324 passed (lib 70, e2e_drop 9, e2e_install 9, e2e_sshd 1, fetch 21, fs_conformance 51, git 17, install 30, pty 23, reconnect 19, search 18, session 50, testkit 6); vr-server 221 passed (lib 65, conn 30, drop 6, fs_read 21, fs_write 31, git 18, pty 16, roots_e2e 6, search 15, watch 13); 545 passed, 0 failed, 0 ignored, exit 0.
- fr1 step 6: guard last (fr1-guard.log). Busy loops: started by fr1-load.sh, killed by its recorded pids in the EXIT trap; `ps` shows none left.

## Re-apply after revert

- Applied `git diff 4629173 f6e6151` with `git apply -3` on top of c3f358f (master + FR-16).
- Conflict: only the `use crate::limits::{...}` import in `crates/vr-server/src/conn.rs`. Kept `WRITE_WAIT` (FR-15), dropped `INBOX_FRAMES` (removed by FR-16). The rest of conn.rs merged cleanly: the FR-15 single deadline for save wait plus grace and the FR-16 byte-bounded inbox (`INBOX_BYTES`) both remain.
- `git diff --cached f6e6151` over crates/vr-server and crates/vr-remote equals `git diff 4629173 master` over the same paths (6 files, +415/-26).
- Helper build (`scripts/build-server.sh` via run-heavy): exit 0.
- `VR_REMOTE_E2E_REQUIRE=1 cargo test --no-fail-fast -p vr-server -p vr-remote`: 552 passed, 0 failed, 0 ignored.
- Guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`: exit 0.
- Logs (worktree): qa-artifacts/FR-15/reapply-build.log, reapply-test.log, reapply-guard.log.
