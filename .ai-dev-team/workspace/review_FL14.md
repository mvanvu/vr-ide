# Review FL14 + FL13 — CHANGES_REQUESTED (2 major, 3 minor)

Scope: `git -C .claude/worktrees/fl13 diff c2d990b..839ad57` (98739d4 + 839ad57). Static review only (batch mode, no cargo). runtime: pending gate.
Tools used: Read, Bash (git diff/grep, plus a short `tail --pid` check with short-lived processes, nothing left running), Skill.

## Findings

[major] crates/vr-ide/src/ssh/tests.rs:837-850 (same pattern: orch/shim.rs:560, orch/heavy.rs:1202, cleanup/tests.rs:837) — a tied wait turns the regression the test guards into a hang with no end
Scenario: sec_s4 guards SEC-S4: `probe` must give up at its deadline while a `setsid` helper keeps stdout open. The helper used to be `exec sleep 305`, which put a limit on the wait. Now it is `exec tail -f --pid=<this test>`, so it lives exactly as long as the test that waits on it. If `read_until` regresses to a blocking read (the bug this test exists to catch), `pr()` never returns. The `took < timeout + 30s` assert is never reached, and the binary hangs until run-heavy's 1800 s timeout, holding one of the 2 heavy slots (D190/D191 describe exactly this harm). The wall-limit tests in shim/heavy/cleanup have the same shape: `sup.wait()` / `h.run` / `prio::run` block on a group whose only end is the kill under test. Whether they hang depends on how the supervisor waits (not verified; uncertain). The cleanup comment at :852 ("a hang detector well under the child's 30 s sleeps") is now false.
Fix: give the tied wait an upper limit as well. For example, add a bounded variant `@TEST_WAIT_MAX@` = `timeout -s KILL 600 <tail …>` for fakes whose process count is not asserted, or use a test-side guard thread that SIGKILLs the helper pid at `timeout + 30s` so the assert fails rather than hangs. Fix the :852 comment too.

[major] crates/vr-ide/src/dialog_tests.rs:662-676 — the fixed-order fallback removes the proof that the sweep ever raced Enter
Scenario: the old `ok_count > 0 && refused > 0` check over the adaptive sweep proved that the offsets crossed the point where a write lands during Enter. Only in that window can a write be lost. Now, when the sweep reaches only one outcome, `Place::After` (no writer while Enter runs) or `Place::Before` (the writer's version is already in place) supplies the other. Neither fallback can place a write in the check→rename window, so by construction neither can catch a lost write. Example: on a loaded run, all 200 sweep runs are refused because every write landed before Enter. The After run then saves, and `keep_mine_never_loses_a_concurrent_write` passes with no write ever concurrent with Enter. The per-run oracle (`assert_no_lost_write_swapping`) itself is intact.
Fix: keep the fallbacks for outcome coverage, but also require race coverage that does not depend on luck. Record `enter_at = Instant::now()` just before `timed(...)`, and assert that at least one `Sweep` run had a writer version with `enter_at <= begun < run.finished`. With 6 versions per run and offsets from 0 to 2×slowest, this holds on any machine. A sweep that never overlapped Enter then fails instead of being covered up.

[minor] crates/vr-remote/tests/common/mod.rs:151, crates/vr-remote/tests/e2e_drop.rs:185, crates/vr-ide/src/orch/shim.rs:592 — "left alone" fakes still outlive a killed test (COST-39)
Scenario: `setsid sleep 991/992` (and the typed `setsid sleep 994`) leave the PTY session, so they get no SIGHUP. When the test process is SIGKILLed (no `Host::drop`/`reap`), they live up to ~16.5 min. The "asserted by name" reason does not rule out a tie: `wait_running` only needs the `sleep 99x` names present. A sibling watcher such as `(tail -f --pid=T /dev/null; kill -9 <pid>) &` keeps the names, and the sweep also removes it. `shim_helper_parent`'s `sleep 300` can be tied to the outer test's pid passed through `HELPER_ENV`, which does not make the test trivial (only a tie to the helper's own pid would). These waits have a limit, so this is minor.
Fix: tie them as described, or record in decisions that waits with a limit of ≤17 min are accepted under COST-39.

[minor] crates/vr-core/src/testutil.rs:552-556 — nothing checks that `tail` supports `--pid`
Scenario: on a host whose tail lacks `--pid` (BusyBox, BSD), `tail -f --pid=…` exits at once with an error. Every `@TEST_WAIT@` fake then ends by itself. Tests such as `a_run_that_exits_normally_leaves_no_background_process` and `dropping_an_unwaited_child_kills_its_group` then check "the sleeper is gone", which says nothing about the kill path. uutils 0.10 here was verified to be fine (see the rule table).
Fix: in `sh_wait_test_end`, check once per process (`OnceLock`) that `tail --pid=<self> -f /dev/null` is still running after about 50 ms, and panic with a clear message if it is not. Or add a vr-core unit test that asserts this.

[minor] crates/vr-server/tests/drop.rs:427 — the killed inner test leaves its tempdir behind on every run
Scenario: `drop_fakes_inner_killed_mid_test` is SIGKILLed, so its `TempDir` (bin/, the fake, `inst/…/vr-server`, a full copy when `hard_link` fails) is never removed. Each run of the outer test leaves one more folder in `CARGO_TARGET_TMPDIR`.
Fix: print the helper's tmp path in the `VR-INNER-READY` line, and have `Inner::drop` remove it after the kill.

## Rule check FL14
| Rule | Result | Evidence |
|---|---|---|
| (1) no fake outlives its test (panic / timeout / SIGKILL) | pass (vr-server, vr-term, vr-ide orch/cleanup/ssh/ai_switch); minor gap in vr-remote / shim_helper_parent (finding 3) | Helper Drop: kill_marked before and after the helper kill, all marker-carrying PTYs recorded (pty.rs:246, drop.rs:151); unmarked opens do not ignore HUP and die when the master closes. Fakes: every `trap ''` and endless loop in the diff now uses `@TEST_WAIT@`/`@TEST_ALIVE@`; ai_switch spinner tied to its agent (`kill -0 $$`), and the agent ends on PTY EOF |
| (2) server kill path still proven | pass | `trap '' HUP TERM; exec tail` keeps SIG_IGN: measured SigIgn 0x4001 (HUP+TERM), and the process survived TERM+HUP. The tie is to the test pid, never the helper, so pty_cancel's `took >= 4s` and the drop/pty ladder checks still need SIGKILL. Same for vr-term `sleep 0.1` (inherits ignored HUP) |
| (3) new tests fail on old code, cannot hang | pass | `drop_helper_drop_kills…`: old Drop only SIGKILLs the helper, so hold/escape survive and `wait_until` fails at 60 s. `drop_fakes_end…`: old hold loops forever and the inner grace is 30 s > the 20 s limit, so it fails. Every wait has a limit (recv_timeout 60 s, 20 s loop), and `Inner::drop` kills the child, markers and server |
| (4) FL13 fixes keep what they guard | fail (dialog, finding 2) | drop.rs grace snapshot is sound (taken before `t0+GRACE`, helper sees EOF after t0); lifecycle notice wait, shell_pwd tag match, ssh retry (each run in its own folder, helper killed by pid), and pty absolute-path test (`.`/empty still exercised) are sound. Per-run data oracle unchanged; race-coverage proof dropped |
| (5) other `trap ''`/endless fakes | pass with finding 3 | grep: remaining `sleep 30/60/300` fakes have a limit and no trap; `while :; do read` (alt_exit, ai_tests) and `while :; do cat` (terminal_tests) die on SIGHUP from the in-process master; ai_switch `deaf` read loop ends on EOF. vr-remote's setsid sleeps: the reason given is weak |
| (6) portability / pid reuse | pass (minor finding 4) | /usr/bin/tail → uutils 0.10.0: exits about 0.5 s after the pid ends, keeps inherited SIG_IGN, treats EPERM as alive (rc 124 on pid 1, like GNU). Reuse is a risk only if the pid is reused before the next poll (≤1 s); after that the tie has already ended. `kill -0` ends on EPERM. A zombie test pid counts as alive until it is reaped (cargo or the subreaper reap it promptly) |
| COST-39 | pass except finding 3 | as (1) |
| BASE notes / Rule compliance | pass | notes carry root cause, changed/left-alone list, gate tests; compile check 0/0 in own target (D194); runtime: pending gate |

## Files read
crates/vr-core/src/testutil.rs read · crates/vr-server/Cargo.toml read · crates/vr-server/tests/drop.rs read · crates/vr-server/tests/pty.rs read · crates/vr-term/tests/pty.rs read · crates/vr-ide/src/{ai_switch_tests,dialog_tests,remote_lifecycle_tests,remote_terminal_tests}.rs read · crates/vr-ide/src/cleanup/tests.rs read · crates/vr-ide/src/orch/{heavy,runtime,shim,watchdog,worker}.rs read · crates/vr-ide/src/ssh/tests.rs read. Followed: ssh/mod.rs `probe`/`read_until`, cleanup/prio.rs `command`, vr-remote common `reap`/FAKE_AGENT, shim_helper_parent.

## Re-check (fix round 1, 839ad57..46511de) — APPROVED (1 minor left)

Read: crates/vr-core/src/testutil.rs, vr-ide/src/{dialog_tests,ssh/tests,cleanup/tests}.rs, vr-ide/src/orch/{heavy,runtime,shim,watchdog,worker}.rs, vr-remote/tests/{common/mod,e2e_drop}.rs, vr-server/tests/drop.rs. Followed: vr-server procs.rs `ladder`/`send` (signals each pid separately, in scan order). Static only; runtime: pending gate.

| # | Finding | Status | Evidence |
|---|---|---|---|
| 1 | tied wait hangs a slot on regression | closed | `@TEST_WAIT_MAX@` = subshell polling `kill -0` with at most 600 polls; `@TEST_ALIVE@` also stops at a `date +%s` deadline. sec_s4's helper no longer `exec`s, is bounded, and is ended with `kill_process_group` (it leads its own session/group, so the subshell and its sleeps go too). A probe that blocks now returns after ≤~600 s and fails `took < timeout+30s`, well under run-heavy's 1800 s. shim/heavy/watchdog/runtime/worker/cleanup sleepers are bounded too. They still inherit `trap '' TERM`, so the group SIGKILL is still what the tests prove. `$!` is the subshell's pid, which stays the same while it lives. Unbounded `@TEST_WAIT@` remains only in vr-server fakes (counts asserted) and the vr-remote watchers: nothing blocks on those, and every wait has its own limit. The cleanup comments are fixed |
| 2 | dialog fallback hides a sweep with no race | closed | `enter_at` is taken right before `timed`. `raced` = a writer version with `enter_at <= begun < run.finished`; the sweep runs until ok, refused and raced have all occurred. `assert!(raced > 0)` comes before the fixed-order fallbacks. Per-run `assert_no_lost_write_swapping` unchanged (oracle not loosened) |
| 3 | left-alone fakes outlive a killed test | closed except `sleep 994` (see below) | FAKE_AGENT (non-interactive `/bin/sh`, so no job control): the background child is not a group leader, so the session-leaving command execs without forking, and `$!` is the escapee. The watcher kills it only after the test pid is gone, and only if `/proc/$p/cmdline` still says sleep (protects a reused pid). Name assertions are kept. False pass: if the server's ladder skipped escapees, the in-session watcher (pid lower than its tail) gets HUP first and dies before it can kill anything. The escapee, forked earlier, is signalled before both on the normal path. Pid wrap could reverse that order; very unlikely, not filed. shim_helper_parent is tied to the outer test's pid (env), so the test is not made trivial; bounded |
| 4 | `tail --pid` unchecked | closed | `tail_with_pid()` OnceLock check (still running after 50 ms, otherwise a panic with a clear message). It cannot fail wrongly; a tail lacking `--pid` that has not yet exited within 50 ms on a very loaded host would slip past it. Acceptable. Unit test `tied_fake_waits_end_with_the_process_they_watch` covers all three forms |
| 5 | inner tempdir left behind | closed | READY line carries `h.tmp`; `Inner::drop` removes it after the kills, only under `CARGO_TARGET_TMPDIR` (an empty path fails `starts_with`) |

[minor] crates/vr-remote/tests/e2e_drop.rs:186-189 — the watcher for the typed `sleep 994` tracks the wrong pid
Scenario: the line is typed into `Program::Shell`, an interactive shell on a PTY, so job control is on. The background job gets its own process group and leads it. util-linux's session-leaving command then forks, its parent exits at once, and `$!` names that short-lived parent, not `sleep 994`. Later `grep -qs sleep /proc/$p/cmdline` finds nothing, so the watcher never kills the escapee. If the test process is killed, `sleep 994` still lives up to ~16.5 min. This does not hurt correctness: the cmdline guard prevents a wrong kill.
Fix: start it from a subshell job so the inner background child is not a group leader: `sleep 993 & ( <leave-session> sleep 994 & p=$!; (@TEST_WAIT@; grep -qs sleep /proc/$p/cmdline && kill -9 $p) & ) &`. It still leaves the session and is orphaned, as before.

## Rule check FL14 (re-check)
| Rule | Result |
|---|---|
| (1) no fake outlives its test | pass (minor gap: e2e `sleep 994`, limited to ~16.5 min) |
| (2) server kill path still proven | pass |
| (3) new tests fail on old code, cannot hang | pass |
| (4) FL13 fixes keep what they guard | pass |
| (5) other fakes / left-alone reasons | pass |
| (6) portability / pid reuse | pass |

Verdict: APPROVED FL14. runtime: pending gate. I could not run a `setsid` probe: the BASE-14 guard denied it, so finding 6 rests on how util-linux setsid behaves, not on a run.
