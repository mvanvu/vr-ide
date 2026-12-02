# FR-4 flaky conn_silence_drops_and_pings_keep_alive
- Files changed: crates/vr-server/tests/conn.rs (test only; src/conn.rs untouched). Worktree .claude/worktrees/fr4 (master merged first).
- Root cause: test timing. silence=400 ms with a ping every 100 ms leaves only 300 ms of slack; a test-thread stall > 400 ms makes the server correctly drop for silence, and `recv` then reports "expected a server message, got Ok(Ok(None))" (line 107). Server loop (src/conn.rs run(): deadline reset on every Msg, Timeout -> Drop(Silence)) is correct.
- Proof of mechanism: mutation (ping sleep 100 -> 1200 ms, silence 1000) fails with exactly `expected a server message, got Ok(Ok(None))`; restored with cp + cmp (backup qa-artifacts/FR-4/conn.rs.orig / conn.rs.fixed).
- Reproduction of the natural flake: not reproduced on the original test (192 runs, 8 lanes + 8 burners on 8 cores, and 32 lanes + 32 burners). Mechanism shown by mutation only.
- Fix: silence 400 ms -> 1000 ms, ping loop 1200 ms -> 2500 ms (2.5 silence windows), margin per ping 900 ms (was 300 ms). Still-caught defects: server that drops too early (< 1 s after a ping) fails inside the ping loop; one that never drops fails `expect_closed` (WAIT 10 s) / the `< 3 s` bound; one that ignores pings drops at 1 s inside the 2.5 s loop. Test now takes ~3.5 s instead of 1.6 s.
- Evidence after fix: loops (qa-artifacts/FR-4/loop.sh) 3x 72 runs at 12 lanes + 12 burners: 0 failures; 2x 192 runs at 32/32 lanes (8x oversubscribed): 0 failures; one earlier 192-run at 32/32 showed 1 failure (a >1 s stall under 8x oversubscription; same error text), not reproduced in 2 repeats.
- `cargo test -p vr-server --test conn`: 28 passed, 1 failed = not mine: conn_helper_source_opens_no_socket_or_fifo — src/search.rs uses `fn accept(` (from master's R-search merge; conn.rs:1059 source scan). Needs its own task.
- guard: cargo fmt --all --check ok; clippy --workspace --all-targets -D warnings finished (one pre-existing vr-remote manifest warning, no error).
- Nothing left running (burners were timeout-bound and killed).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| test timing helper | tests/conn.rs | reused Client/opts |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| SEC-R20 | pass | test still asserts drop on silence (Drop(Silence)) and keep-alive by pings across 2.5 windows; mutation shows stall>silence fails |
| BASE (all) | pass | guard as written; only tests/conn.rs changed; mutation restored via cp+cmp (BASE-51); notes at start; no commits |
| COST (all) | pass | loops via bounded timeouts, burners self-terminate, clippy via run-heavy.sh, nothing running |

## Round 2 (reviewer: lower bound)
- Added after `expect_closed` in tests/conn.rs: `assert!(quiet.elapsed() >= 850 ms, "no drop before the silence window has run out")` (1000 silence - 100 ms since last ping - 50 slack; load only delays the drop).
- Mutation (silence 1000 -> 500, i.e. a server with half the window; backup qa-artifacts/FR-4/conn.rs.fixed2, restored with cp + cmp): fails at conn.rs:534 "no drop before the silence window has run out". Restored, test passes (3.44 s).
- Loaded loop (12 lanes + 12 burners, 72 runs): 0 failures. Guard as written: fmt ok, clippy finished (same pre-existing vr-remote manifest warning).
- Rule compliance unchanged: SEC-R20 pass (now also catches an early-dropping server), BASE pass, COST pass. Nothing left running.

## Round 2 (opus, bug mode: still flaky 3/11 under load 6-8 after the 1000 ms window)
- Worktree .claude/worktrees/fr4b (branch fr4b-task, base master f2e48da). Backups: qa-artifacts/FR-4/r2/{src_conn.rs.orig,tests_conn.rs.orig}.
- Progress: read notes, review_R5 oracle check, tests/conn.rs, src/conn.rs run()/reader/writer. Server loop resets the deadline when the loop dequeues an Input::Msg; no batching or timed waits in the Pong path.
- Progress: temporary trace (backups above) — server records srv-read (reader got Ping(7777)), srv-loop (loop dequeued it, deadline reset), srv-timeout; test records cli-send/cli-sent/cli-pong/cli-woke and dumps on failure. Loop qa-artifacts/FR-4/r2/loop_full.sh runs the WHOLE conn binary (as crate runs do) 48x, 4 lanes + 6 burners, under run-heavy (nice 10) — background task blxvnse58.
- Progress: loops so far 0 failures — a) 48 full-binary runs, 4 lanes + 6 burners, run-heavy; b) 24 full runs, tests nice 10 vs 8 nice-0 burners; c) 16 full runs nice 10 vs 12 burners; d) 32 single-test runs, 8 lanes, nice 10 vs 24 nice-0 burners. Hop maxima (stats.py over stats.txt): worst server loop gap between two dequeued pings 266 ms (c) / 365 ms (d); slowest hops are thread wakeups (client sleep 100 ms -> up to 228 ms; pipe->reader up to 64 ms; reader->loop up to 81 ms). CPU contention alone does not reach the 1000 ms window. Trace now also records per-thread run delay (/proc/thread-self/schedstat) and major/minor faults. e) 160 full runs under run-heavy with only the host's own load: background task bbbz6m315.
- Progress: e) 160 full-binary runs under run-heavy at load 10-16: 0 failures, worst loop gap 213 ms. History of every logged sighting (qa-artifacts/*/: R5 red-mutations = intended, R10 crate.log, R13 postmerge.log, R11 qc/postmerge-test.log): every unplanned failure came from a run that rebuilt 2-10 crates right before the tests (fresh relink of all test binaries); all reruns without a rebuild passed. R10/R13 ran the old 400 ms test; only R11's 15:53 run (worktree r11 @ defc26f) is on the 1000 ms version, and its "3 of 11" runs have no stored log. g) loop_build.sh: touch lib.rs (mtime only) + whole `cargo test -p vr-server` x20 under run-heavy — background task bks5hc8mx.
- REPRODUCED (g, iteration 19 of 20, load 9.8): qa-artifacts/FR-4/r2/g/it19.log. Trace (ms from the server dequeuing Hello): `0.0 srv-loop` (Hello) -> `1478.5 srv-timeout` -> `1478.6 cli-send` (first Ping). The client could not ping before it had the Welcome; the server spent 1478 ms handling Hello on the loop thread and then dropped for "silence" at once (recv_timeout(0)), rundelay 0 ms on the loop thread = blocked, not starved.
- ROOT CAUSE (real server defect, SEC-R20 measurement): `Conn::run` reset the silence deadline BEFORE `on_msg`, so time the loop spends handling a frame counts as client silence. Hello runs on the loop thread and `hello::install_id` creates the id with `sync_all()`; right after a relink (GBs of dirty pages) that fsync takes > 1 s. Explains every sighting: all unplanned failures came from runs that rebuilt crates just before testing; reruns without a rebuild passed; CPU load alone never got near (worst gap 365 ms in 280 runs).
- FIX src/conn.rs `Conn::run`: the deadline is set after `on_msg` returns (one moved line + a why-comment). Production effect: a slow Hello/install-id fsync no longer eats into the 30 s window; a truly silent client still drops after `silence` of waiting.
- RED -> GREEN: new unit test `conn::tests::conn_slow_frame_handling_is_not_client_silence` (src/conn.rs tests module) — loop busy on one Ping for 2x silence (writer state held), client answers silence/3 after release, then EOF. Old code: 3/3 FAILED `left: Some(Silence) right: Some(Eof)`; fixed: 3/3 ok (0.76 s). First draft passed on old code (lock taken before the loop reached recv); fixed by waiting for Pong(0) + 50 ms before locking.
- Instrumented copies kept as qa-artifacts/FR-4/r2/{src,tests}_conn.rs.instrumented; project files restored from .orig with cp + cmp (both identical) before the fix.
- Verification loops on the fix: background task bbvgvqzif (h: 30x relink + whole package; i: 64 full conn-binary runs, 4 lanes + 6 burners).
- Resume after usage-limit stop: loop h (fix, relink + whole package) got 23 complete iterations, 0 failures (load 1.5-7.2, it24 cut off by the stop). Loop i never ran. Running qa-artifacts/FR-4/r2/verify_fix.sh under run-heavy: j) 20x relink + whole package, k) 64 full conn-binary runs, 4 lanes + 6 burners, uptime logged.
- j) fix, 20x relink (touch lib.rs) + whole `cargo test -p vr-server` under run-heavy, load 7.6-22.4 (`uptime` 16:46 13.53 -> 16:58 17.94): 20/20 rc=0, 0 failures. k) 64 whole conn-binary runs, 4 lanes + 6 burners, load 17.9 -> 24.4 during -> 32.4: 0 failures. h) earlier, 23 complete relink iterations at load 1.5-7.2: 0 failures.
- Low load vs load: the failure is not a CPU-load effect — 280 old-code runs at load up to 16 + burners never failed (worst loop gap 365 ms); the only reproduction (g it19, load 9.8) was the slow Hello fsync right after a relink. A low-load old-code relink loop was not run (host load stayed 2-30 from other agents); the trigger is fsync latency, which a relink can cause at any CPU load.
- tests/conn.rs unchanged: the R5 oracle (never-drop, too-early drop via >= 850 ms bound, ignored pings) is intact. No test-only timing change.
- Final: guard as written (fmt --all --check ok; clippy --workspace --all-targets -D warnings finished, rc=0, only the pre-existing vr-remote manifest warning). `cargo test -p vr-server` unfiltered: lib 58, main 0, conn 29, drop 3, fs_read 18, git 17, pty 12, search 15, watch 13, doctests 0 — all ok.

## Rule compliance (round 2, opus)
| Rule | Status | Evidence |
|---|---|---|
| SEC-R20 | pass | silence window now measures client silence only; red->green unit test; oracle in tests/conn.rs untouched |
| BASE | pass | reproduce-first (g it19), root cause, minimal fix, backups + cp/cmp restore, guard as written, whole package once |
| COST | pass | loops and heavy runs under run-heavy in background, burners bounded by timeout and killed by the script; nothing left running |

## Round 2 test fix
- Merged master into fr4b-task first (D60), clean merge.
- `crates/vr-server/src/conn.rs` test `conn_slow_frame_handling_is_not_client_silence`: silence 300 -> 500 ms (lock held 2x silence); after `drop(held)` it polls (5 ms, bounded by WAIT) until `out.lock().inter.len() >= 2` (Pong(1) queued), then sends `Input::Eof` at once. No sleep, no Ping(2). Source untouched.
- Red on old code (deadline line moved back before `on_msg`; copy in qa-artifacts/FR-4/conn.rs.r2, restored with cp, cmp identical): 3/3 `left: Some(Silence) right: Some(Eof)`.
- Green on fix: 30/30 alone.
- `cargo test -p vr-server` plain: all binaries ok (63 lib, 29, 3, 19, 27, 18, 13, 5, 15, 13 passed, 0 failed). `--features testkit`: all ok (63 lib, 29, 3, 21, 27, 18, 13, 6, 15, 13, 0 failed).
- Guard as written (`cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`): exit 0 (only 2 manifest warnings, pre-existing).
- Outputs: qa-artifacts/FR-4/r2_plain.txt, r2_testkit.txt, r2_guard.txt.

| Rule | Status |
|---|---|
| BASE-3 (red then green) | pass |
| BASE-10 (related tests + guard) | pass |
| BASE-14 (background, no polling) | pass |
| BASE-25 (guard as written) | pass |
| BASE-38 (no fmt on other files) | pass |
| BASE-51 (copy, cp restore, cmp) | pass |
| BASE-24 (no commit) | pass |
| SEC-R20 | n-a (test only) |
| COST-9 (nothing left running) | pass |

DONE
