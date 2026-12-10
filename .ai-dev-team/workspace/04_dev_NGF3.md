# NGF3 gate fix: remote_guard_sweep_every_registered_command flaky

Mode: bug (reproduce first). Side: be. Base: master 7fcbd1a. Scope: crates/vr-ide/tests/remote_guard.rs only. No production code was changed.

## Status: DONE (continuation)
Red proofs, 3 sweep runs alone, the whole target, rustfmt and clippy are done; the "Left" list below is closed (see "Progress (continuation)" and "Commands run (continuation)").

## Progress
- Read NGF1 round 2 notes, the gate log (qa-artifacts/NG/r_test.log) and the alone-run logs (qa-artifacts/NGF1/r2-remote_guard*.log).
- Backed up the test file to qa-artifacts/NGF3/remote_guard.rs.orig (BASE-51). This is the pristine 7fcbd1a version and the only baseline for `cmp`.
- Every sweep window starts a server login shell: `App::place_up` -> `terminal::add_ssh_main_tab` (src/places.rs:407, since 4b3a3a4, 2026-12-01). So every step opens one PTY session, and `close(app)` -> `terminal::shutdown` ends it. This is not new with N3d. The shells have had the process HOME since b707493 (2026-12-08).
- Debug run 1: instrumented copy, run alone (qa-artifacts/NGF3/dbg1.log). Green in 65.41 s. `close(app)` took 10-125 ms per step, in two groups: ~20 ms and ~100 ms (the second is the server run loop's 100 ms TICK). When the next step's `wait_left` had threads kept, they were gone within 0.1-11 ms. Every session ended inside `close`.
- Debug run 2: same instrumentation, pinned to one CPU with `taskset -c 0` (dbg2-onecpu.log). Green in 62.61 s with the same picture: kept threads were gone within about 11 ms. CPU contention alone does not delay the end of a session.
- Removed the debug lines with `cp` from the backup; `cmp` = 0.
- Then wrote the fix (below). The new self-test passed on its own: `test result: ok. 1 passed; 0 failed; ... finished in 2.50s` (qa-artifacts/NGF3/fork-green.log).

## Progress (continuation)
- Checked the restore: `cmp` of crates/vr-ide/tests/remote_guard.rs with qa-artifacts/NGF3/remote_guard.rs.fix = same. Logs from the first session: red1.log (fork wait mutated: case (a) FAILED with the test binary's argv, as expected), red2.log (close replaced by forget: "left running past the bound", as expected), sweep1-3.log (sweep exact green 3 times).
- whole.log (first whole run, cut short): `remote_guard_children_wait_for_a_forked_child_to_exec ... FAILED` beside the other tests, with no failure text (the log ends before the summary). Every test in the target holds LOCK, so no other test runs at the same time. Rerunning the whole target to get the message (qa-artifacts/NGF3/whole-diag.log).
- whole-diag.log: 24 passed, 1 failed in 556.06 s. The failure: `remote_guard.rs:4236 read after its exec, left: "", right: "/bin/sleep 30"` (case (a)). The child was read with no command line at all.
- Root cause (harness race): during `execve` the kernel shows an empty `/proc/<pid>/cmdline` for a moment. After the new memory map is in place and before the new image's arguments are set up, `get_mm_cmdline` returns nothing while `mm->env_end` is 0. Case (a) reads every 1 ms while the child sits in `pre_exec`, so one read can land inside that window. `not_execed` returned false for the empty command line, the wait ended, and the child came back as `""`. This is not only a self-test problem. Every user of `children()` skips an empty argv as "an exited child not reaped yet", so a real server child caught inside its exec slipped past the checks (fails open). The window is wider under load, which is why the run beside the other tests, on a loaded host, hit it and the alone run (fork-green.log) did not.
- A second weakness in the same function: it waited per pid while it was still walking the task folders. A child whose starting thread ends moves to another thread's `children` file (the kernel gives it to a live thread of the same process). If that file had already been read, a scan stretched by a wait missed the child. The self-test's own pid lookup also took "any new pid in the children files" as its child, so a late child of an earlier test could be picked instead.
- Fix (tests/remote_guard.rs only):
  - `children_within` reads every `children` file first, then waits per pid.
  - A pid is unsettled while `not_execed`, or while its argv is empty and it has not `exited` (zombie or gone). Unsettled pids are read again every 1 ms up to the one bound.
  - At the bound, a running child still without a command line is reported by its program file (`/proc/<pid>/exe`, or a marked text when that cannot be read). It is never reported as `""`, so the checks still judge it (fail closed). An exited child keeps `""` and is skipped as before.
  - Self-test: the child sends its own pid through a pipe from `pre_exec` (getpid plus one write, no allocation). There is no longer a guess from the children files.
  - New case (c): `/bin/sh` started with `arg0("")` and an open stdin is a running child with no command line. It must come back as `canonicalize("/bin/sh")` and only after the bound.
- Red proof 3 (qa-artifacts/NGF3/red3.log): the copy with the empty-argv wait and fallback removed reproduced the gate failure alone: `read after its exec, left: "", right: "/bin/sleep 30"` in 0.50 s. Restored with `cp` from remote_guard.rs.fix2; `cmp` = same.
- Red proof 4 (red4.log): only the program-file fallback removed: `named by its program file, left: "", right: "/usr/bin/dash"`. Restored with `cp`; `cmp` = same.
- Green alone (fork-green2.log): `test result: ok. 1 passed; 0 failed; ... finished in 2.61s`.
- rustfmt on this file also re-wrapped three lines of the first session's `run_state` (same task diff).

## Symptom 1: "a local child process: <the test binary> --exact …" (NGF1 alone run 1)
- Root cause (harness race, now fixed): the in-process server's programs are children of the test process. That covers each window's login shell, spawned with fork plus `pre_exec`: setsid, TIOCSCTTY, fchdir, and the cloexec walk over /proc/self/fd, which widens the window. It also covers the server's git and other spawns. Between fork and exec such a child still has the test binary's `/proc/<pid>/exe`, its cmdline and its cwd, because the fchdir to the server folder runs just before exec. When `children()` catches the child in that window, `alarms` judges it as the test binary running in the crate folder, which is neither an allowed program nor a server folder.
- Fix in tests/remote_guard.rs:
  - `children_at(tasks)` now calls `children_within(tasks, ANSWER)`.
  - For each child, `children_within` reads the cmdline again every 1 ms while `not_execed(pid, cmd)` holds, with one bound for the whole read.
  - `not_execed` is true when the cmdline equals `/proc/self/cmdline` and `/proc/<pid>/exe` has the same dev/inode as `/proc/self/exe`. If exe cannot be read it is also true (read again). A child that is gone yields an empty cmdline and is skipped as before.
  - Fails closed: a child that has not exec'd at the bound is reported as it is, with the test binary's argv, so it still alarms.
  - Every user of `children()` benefits: `alarms`, `seen_turn`, `keep_left`, `wait_left`, `wait_shells_ready`, `server_spawns`, `started_since`.
- Test: `remote_guard_children_wait_for_a_forked_child_to_exec`.
  - Case (a): a child holds 500 ms in `pre_exec` before exec'ing `sleep 30`. `children_at` returns `"<sleep> 30"`.
  - Case (b): a child holds 2 s, read with `children_within(…, 100 ms)`. It comes back with this process's own argv (fail closed).
  - The pid is found from the raw `children` files while `spawn` blocks on a thread.

## Symptom 2: gate "search.replace_project None: left running past the bound: vr-remote-pty-c/o, vr-server-pty-r, vr-server-pty-w, vr-ide-remote-p"
- What the gate list shows: the session was kept by the step before, `search.prev_result (tab …, cursor on …)`, because `wait_left` reports with the label of the step that waits.
  - tid 2494160 `vr-server-pty-w` is the waiter, spawned before reader 2494161. The writer ended.
  - `vr-remote-pty-ctl` is alive, so the `RemotePty` control was never dropped. `vr-ide-remote-pty` is alive, so the start had been handed over (path A below), not closed while starting.
  - So the server's login shell was still alive more than 5 s after `close`.
- How a remote terminal ends today:
  - Path A, handed over: vr-term `Terminal::kill` sends PtySignal HUP, waits 300 ms, sends PtySignal KILL (server `procs::kill_now`), waits 300 ms. In both debug runs the shell died on the HUP inside `close`.
  - Path B, closed while starting: the link is dropped, which cancels the stream, and the server runs the ladder: HUP, TERM at 1 s, KILL at 5 s, sweep until 6 s.
- Hypothesis (not reproduced; the same tree is green alone and on one CPU): a SIGKILL had already been asked for within ~0.3 s of close, yet the shell was not reaped 5 s later. Either the kernel could not finish the kill (the shell held in uninterruptible IO or swap-in), or the in-process server's threads were starved.
  - Supporting evidence: during these runs the host showed swap 5.8/8.0 GB used and IO pressure (full avg10) of 25%, with another project's container build holding the heavy slot. Source: the run-heavy header in qa-artifacts/NGF1/r2-remote_guard.log. That header is from NGF1's alone run at 13:00; the gate log (r_test.log, 12:33-12:51) has no header. The gate's remote_guard target took 569.50 s, against ~60 s for this test alone.
  - So far no evidence of a product path that leaves a terminal running after its tab closes.
- Bound decision: unchanged. ANSWER (5 s) is far above what the product needs in path A (HUP, then KILL after 300 ms, then the server's KILL sweep of at most 1 s). Raising it would only hide a real leftover. Path B can legitimately take up to 6 s (procs.rs ladder), but the gate case was path A.
- Diagnostics added so the next red explains itself: when `wait_left` reports anything past the bound, it adds `(context) a server program still running: pid … state X wchan … sig pnd/shd/blk/ign [...]` (`run_state`) for each live on-server child. A `D` state then shows the kernel stall; an ignored or blocked HUP shows in the masks.
- Out-of-scope observation (from reading the code only, not verified by a run): crates/vr-ide/src/commands/terminal/remote.rs `run()` holds `inner` (Arc<RemotePty>) and the Arc<Deferred> (whose `st.inner` holds it too) until `io::copy(from_server, out_w)` ends. That happens only on the server's answer, or on the next output write after the tab closed. So `RemotePty::drop` (cancel, which starts the server ladder) does not happen when the tab closes, although its comment says "whatever signals did or did not reach it (AC-R9 tab close)". If both PtySignal calls are lost or fail, a silent program outlives its tab until the connection ends. Possible fix for the leader to schedule: drop the thread's `inner` clone and its Arc<Deferred> after `hand_over`.

## Files changed
- crates/vr-ide/tests/remote_guard.rs:
  - `children_at` -> `children_within` + `not_execed` (fork wait).
  - `run_state` and the context lines in `Sweep::wait_left`.
  - New test `remote_guard_children_wait_for_a_forked_child_to_exec`.
  - Continuation: `children_within` reads all `children` files before any wait, treats a running child with no command line as unsettled, and names such a child at the bound by its program file. The self-test gets its pid through a pipe, and case (c) was added.

## Tests added
- crates/vr-ide/tests/remote_guard.rs::remote_guard_children_wait_for_a_forked_child_to_exec
  - (a) A child read while it waits for its exec, or inside its exec, comes back as the program it runs.
  - (b) A child that has not exec'd at the bound comes back with this binary's argv (fail closed).
  - (c) A running child with no command line comes back by its program file, after the bound.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| "child has ended" check | tests/remote_guard.rs `grep -n "fn exited"` | reused `exited` (zombie or gone) |
| pid of a forked child before exec | std | `std::io::pipe` + `pre_exec`; no new dependency |

## Left (closed in the continuation; kept as the record)
1. Red proof, fork wait: copy remote_guard.rs to qa-artifacts/NGF3/ (e.g. `remote_guard.rs.fix`), mutate `children_within` so it does not wait (change `while not_execed(...)` to `while false && ...`), and run `--exact remote_guard_children_wait_for_a_forked_child_to_exec`. Expect case (a) FAILED, with the test binary's argv for the child. Restore with `cp` and `cmp`.
2. Red proof, leftover session: in the copy, change `close()` to `std::mem::forget(app)` (the window never ends its terminal), then run the sweep exact. Expect "left running past the bound: vr-ide-remote-p…" plus the context lines. Restore with `cp` and `cmp`.
3. The sweep exact `remote_guard_sweep_every_registered_command` 3 times, one after another, through run-heavy (CARGO_TARGET_DIR=qa-artifacts/NOAI/target, logs in qa-artifacts/NGF3/).
4. The whole remote_guard target once.
5. `rustfmt --edition 2024 --check crates/vr-ide/tests/remote_guard.rs` (this file only), and clippy if the leader wants it.
6. Add `## Failure cases`, `## Self-review` and `## Rule compliance` (BASE-3, BASE-11, BASE-51, BASE-54, COST-5, COST-26, and USER-13/20/21 with the quoted texts from the brief), then run `$TEAM_BIN/rule-checks.sh notes-table <notes>` until it prints ok.
7. Remove qa-artifacts/NGF3 copies after `cmp`, and delete the scratch debug logs if they are not wanted (dbg1.log and dbg2-onecpu.log hold the evidence above; keep them).

## Commands run (trimmed)
- dbg1 (instrumented, alone): `test result: ok. 1 passed; 0 failed; … finished in 65.41s`
- dbg2 (instrumented, taskset -c 0): `test result: ok. 1 passed; 0 failed; … finished in 62.61s`
- fork-green (final code, new test alone): `test result: ok. 1 passed; 0 failed; … 24 filtered out; finished in 2.50s`, with no warnings or errors in the log.
- Nothing left running (all runs finished, exit 0).

## Commands run (continuation, each through run-heavy, one at a time, CARGO_TARGET_DIR=qa-artifacts/NOAI/target)
- sweep1-3.log (first session, the `.fix` version): `test result: ok. 1 passed; 0 failed; … finished in 43.22s` / `44.26s` / `42.52s`.
- whole-diag.log (the `.fix` version, whole target): `test result: FAILED. 24 passed; 1 failed; … finished in 556.06s`; `read after its exec, left: "", right: "/bin/sleep 30"`.
- red3.log (mutation: no empty-argv wait and no fallback): `FAILED … read after its exec, left: "", right: "/bin/sleep 30"` in 0.50s. Restored, `cmp` same.
- red4.log (mutation: no fallback): `FAILED … named by its program file, left: "", right: "/usr/bin/dash"`. Restored, `cmp` same.
- fork-green2.log (final, alone): `test result: ok. 1 passed; 0 failed; … 24 filtered out; finished in 2.61s`.
- whole2.log (final, whole target `cargo test -p vr-ide --test remote_guard`): `test result: ok. 25 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 568.59s`. This includes `remote_guard_sweep_every_registered_command ... ok` on the final `children_within`.
- clippy.log `cargo clippy -p vr-ide --tests -- -D warnings`: `Finished dev profile … in 12.03s`, no warnings.
- `rustfmt --edition 2024 --check crates/vr-ide/tests/remote_guard.rs`: clean (exit 0).
- `cmp crates/vr-ide/tests/remote_guard.rs qa-artifacts/NGF3/remote_guard.rs.fix2`: same, before the copies were removed.
- Nothing left running: every run ended (exit 0 or the expected 101 for the red proofs), and no background task is left.

## Failure cases
- Test-harness race between parallel tests in one process: n-a for parallel runs, because every test in the target holds `LOCK`, so two tests never run at once (checked: each `#[test]` body or its `session_case` starts with `lock(&LOCK)`). A late child of an earlier test can still appear during the self-test. That is covered by test remote_guard.rs::remote_guard_children_wait_for_a_forked_child_to_exec, whose pid now comes from the child itself through a pipe and is no longer "any new pid".
- Reading /proc of children that belong to another test: `children()` judges every child of the process by design (an earlier test's leftover is a finding). A child caught inside its exec (empty command line) is test remote_guard.rs::remote_guard_children_wait_for_a_forked_child_to_exec case (a) (red3.log) and case (c) (red4.log).
- A child moving to another thread's `children` file when its starting thread ends: every file is read before any wait, which shrinks the window to one pass over the task folders. There is no dedicated test: the move cannot be forced at a chosen moment. The whole target (whole2.log) passes with it.
- Fail closed kept: a child that never exec'd still comes back with this binary's argv (case (b)). A running child with no command line comes back by its program file, never as `""` (case (c)). Only an exited child (zombie or gone, `exited`) keeps `""`.
- A time limit on every wait: one bound (ANSWER, 5 s) for the whole read, unchanged (D-NOAI-8, NGF3 bound decision).

## Self-review
- Scope: only crates/vr-ide/tests/remote_guard.rs changed (`git diff --stat 7fcbd1a`). No production code and no goldens.
- Could the new wait slow the target? It waits only on a running child with an empty command line, which lasts the length of an exec, or on one that is not exec'd. Zombies return at once (`exited`). The whole target took 568.59 s, against 556.06 s for the run before the fix and 569.50 s at the gate.
- Could the program-file name make a check pass that should fail? It is reported only after the bound, and only for a running child. The checks then judge it by its folder and its program name, just as for any other child. Before, the same child was skipped (`argv.is_empty()` -> continue), so this only adds checks.
- `pre_exec` in the self-test runs getpid, one `write` and nanosleep. All three are async-signal-safe, and nothing allocates (a fixed 4-byte buffer).
- Case (c) needs a program that runs with an empty argv[0]. `/bin/sh` (dash) does. The coreutils here are a multicall binary that dispatches on argv[0], so they were not used.
- The comments say why (the kernel window, the thread move) and carry no bug history.
- USER-21: the test data uses /bin/sh, /bin/sleep and the test's own temp folders. No names of other projects, hosts or accounts.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | red3.log (gate failure reproduced alone: `left: ""`), red4.log (`named by its program file`), red1/red2 from the first session; green: fork-green2.log, whole2.log 25 passed |
| BASE-11 | pass | no checkout/restore/stash/switch; mutations undone with `cp` from qa-artifacts/NGF3 copies |
| BASE-51 | pass | copies `remote_guard.rs.fix2` (and `.fix`/`.orig`) taken before each mutation; restored with `cp`; `cmp` same before hand-back |
| BASE-54 | pass | logs and copies only in qa-artifacts/NGF3; target dir qa-artifacts/NOAI/target; copies removed after `cmp` |
| COST-5 | pass | related tests only (the self-test, the sweep, the remote_guard target for this gate fix); nothing left running |
| COST-26 | pass | whole remote_guard target run once as the gate fix's related set (brief); no full suite |
| USER-13 "vr-ide code is the primary decision maker. Every decision that code can make deterministically (switching accounts, clearing context, answering or refusing prompts while away, choosing the next task, retrying, merging when checks pass, picking defaults) is made by vr-ide code, not left to the model or to the user. The model is asked only for what code cannot decide (understanding text, writing code, judging a design), and even then vr-ide validates the answer and acts on it itself. Plans, specs, reviews and developers apply this to every feature: a design that relies on the model to remember, notice or choose something code could do is a review finding." | pass | the harness decides (wait, bound, name by program file) in code; no model or user step added |
| USER-20 "Rust builds never run in parallel ... heavy_slots stays 1 (one compiler process at a time machine-wide for this project)" | pass | every cargo command through run-heavy, one at a time (whole runs in background, nothing in parallel) |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company. Examples use neutral placeholders: example.com, host.example, id_example, user@example.com, project-a." | pass | new test data: /bin/sh, /bin/sleep only; notes name no other project (the run-heavy header quoted in logs is not copied into notes) |
n-a: BASE-1, BASE-2 (test-only change, no contract) · BASE-7 (no commit; the leader commits)
