# Review P4-2g (follow-up of P4-2a mergefix3 finding 1 + spy note)

Verdict: **CHANGES_REQUESTED**

Scope: `git -C .claude/worktrees/p4-2g show HEAD` (6f5bcd3). Also read: 04_dev_P4-2g.md, qa-artifacts/P4-2g/{red1,red-m1b,red-m2b,diag2,gate2}.log, crates/vr-remote/src/watch.rs:200-340 (what the exempted threads run).

## Files read
| File | Status |
|---|---|
| crates/vr-ide/tests/remote_guard.rs | read (whole diff + `children`, `alarms`, `own_team`, `step_in`, `finish`) |

## Findings

1. [major] crates/vr-ide/tests/remote_guard.rs:910-924 (`seen_turn`): the child list is read once, before the wait. A child spawned after that read by a thread the wait covers is never waited for.
   - Scenario: an act starts remote and starts thread T. T sleeps 100 ms, then spawns `git fetch` in `<state>/team` without waiting and returns. The act then runs `remote.disconnect`. `pids` is `[]`. The wait ends as soon as T ends, which is right after `spawn` returns. `seen_remote` then samples the spy log before the spy's `printf`. The line lands at an index at or above `remote_upto`, the step ends local, and `own_plugin_git` exempts it. This is the race from finding 1, moved one hop into a thread. Spawning from a job thread is how the product spawns (git.rs, orch/worker.rs).
   - Fix: re-read `children()` on every poll inside `ended()`. Keep the union of all non-server pids seen and require each one to be `exited`. No pump runs during the wait, so every new child belongs to the remote window. Add a row for this case: a thread spawns the delayed `sh -c 'sleep; exec git fetch'` and ends.

2. [major] crates/vr-ide/tests/remote_guard.rs:1121-1133: `before` is taken after `make` and `draw`. In the pump branch it is taken again right before each pump. Threads the remote window started earlier are therefore not waited for.
   - Scenario: the act is `remote.disconnect` with a tab open. The act ends still remote because a dialog is pending, then a pump answers the dialog and the window turns local. That is the real path in diag.log. During the act, the remote window started thread T, which writes `<state>/team/x` 1 s later. The pump's `before` already contains T, so `seen_turn` waits only for threads that pump started. T's write lands after the sample. `own_team` accepts it because `local_from` is `Some` and the name is not in `team_remote`.
   - The same gap applies to a thread started by `make` or `draw` while the window is remote.
   - Fix: capture `before` once, at the start of `step_in` before `make`, and pass that one set to every `after` call. Rerun the sweeps. If a long-lived product thread other than the watch threads then runs into the bound, exempt it by exact name with the same proof as diag2. Add a pump-turn row (the thread is started in the act and the turn happens in a pump).

## Answers to the brief
- 1a. Spawns made while the window was remote: exempted in the cases of findings 1 and 2. Otherwise no: children alive at the turn are waited for, a timeout sets `local_from = None`, and `pids_remote` blocks `plugin_child`.
- 1b. Leaving out children whose cwd is under the server root is safe. They stand in for server processes, and terminals and agents there live long and would only run into the bound. Their own spy lines carry the server cwd and are skipped by `on_server` anyway.
- 2. PID reuse: `pids_remote` only removes exemptions, so it cannot cause a false pass. A false alarm or a fail-closed timeout (`exited` on a reused pid) needs a pid wrap within one test, and `pid_max` is 4194304 here, so that is negligible. Side effect, fail closed: a pump that turns the window local also runs the local window's first poll (diag.log). Its git child is then put in `pids_remote` and reported. The sweeps are green today (gate2), so this is no finding.
- 3. `connection_thread` matches the comm exactly. Because comm keeps 15 bytes, that acts as a match on the `vr-remote-watch` prefix. Today only the two vr-remote threads have that prefix (watch.rs:220, :240). `pump`, `run` and `deliver` only forward events on channels (`hub.dispatch` → `tx.send`). They do no local file I/O and spawn nothing, so they cannot write or spawn locally after the sample. The diag2 reasoning holds: the timeout shows `pids []` and the 2 watch threads, and the step fell to fail closed.
- 4. The red proofs are real:
  - red1 shows all 3 rows missed on the old harness. Rows 1 and 3 have `end` = `[]`, so the exemption is total, not just late.
  - red-m1b (wait removed) turns rows 1 and 3 red.
  - red-m2b (pid rule removed) turns row 2 red.
  - Each mutation log ends with `restored`.
  - The `early` asserts prove that each write lands after the act.
  - BASE-45 is kept: the `-` lines only narrow exemptions, and no assertion was removed or loosened.
- 5. The spy comment is accurate: about 8 KiB in one write(2), O_APPEND keeps that write whole, and a torn line is reported (fail closed).
- 6. `git show HEAD | grep -nE '\|\| true|&& false'` prints nothing (exit 1).

## Rule check P4-2g
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only remote_guard.rs |
| BASE-3 | pass | red1, red-m1b, red-m2b as above; findings 1 and 2 need a new row each |
| BASE-4 | pass | notes match the logs |
| BASE-10 | pass | gate2: 14/14 twice, guard exit 0 |
| BASE-16 | pass | reuses `children`, `threads`, `seen_remote`, `step_in` |
| BASE-45 | pass | no assertion loosened |
| BASE-51 | pass | `restored` in red-m1b, red-m2b, diag2 |
| USER-13 | pass | all exemptions are decided by code; a timeout fails closed |
| D125 | pass | no account or state store read |

---

# Re-review P4-2g fix round 1 (3338967 vs 6f5bcd3)

Verdict: **APPROVED**

Scope: `git diff 6f5bcd3 3338967` (remote_guard.rs only, +149/-31). Also read: 04_dev_P4-2g.md "## Fix round 1", qa-artifacts/P4-2g/r1/{red,red-m3,red-m4,red-m5,diag,green,gate}.log, crates/vr-core/src/watch.rs:142-150 and :322-334, and the notify-9.0.0 inotify.rs:425 / notify-debouncer-full-0.8.0 lib.rs:1309 thread names.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/tests/remote_guard.rs | read (whole round diff) |

## Earlier findings
1. Fixed (major 1). `ended()` now reads `threads()` first and `children()` second on every poll. It keeps the union of every pid seen and requires each pid to have `exited` or to run under the server root. That order closes the window between "a thread spawned, then ended" and the child list. A reaped pid gives `exited` = true no matter what `read_link` returns.
2. Fixed (major 2). One `before = threads()` is taken at the top of `step_in`, before `make`, and every `after` call (the act and each pump) uses it. Threads that `make`, `draw` or the act started are now waited for.

## New rows and red proofs
- On the 6f5bcd3 harness (r1/red.log) all 3 rows miss. "git from a thread" shows only the `/bin/sh` child alarm, and the make and pump rows show `[] []`, so the exemption was total.
- Each mutation turns exactly its own row red, and each log ends with `restored`:
  - m3 (child list read once): "git from a thread"
  - m4 (`before` taken after `make`): "team by a thread of make"
  - m5 (fresh thread set per pump): "team then a turn in a pump"
- Each row asserts its precondition: the child or name is absent when the act returns, the window ends local, and in the pump row the act leaves it remote and the pump turns it local.
- `remote_guard.rs.keep` is byte-identical to HEAD (`cmp`).
- gate.log: 14/14 twice, guard exit 0.

## `in_pump` seam
It is set only at remote_guard.rs:2380, in the self-test row, and runs once (`take()`). It is `None` in every product sweep. The old comment "(a dialog answer)" was wrong, and the new comment states that no product pump turns a window local.

## `notify-rs inoti` / `notify-rs debou`
- The match is by exact comm against 15-byte prefixes of notify's "notify-rs inotify loop" and "notify-rs debouncer loop".
- No product thread can match.
  - The static names in crates/ all start with `vr-`, `plugin-`, `team-` or `run-record`.
  - The dynamic names are `worker-<id>`, `monitor-<id>`, `vr-remote-pty-*` and `vr-server-pty-*`.
  - The only other notify thread is "notify-rs poll loop" (comm "notify-rs poll "), which is not listed.
- The debouncer's handler is vr-core `deliver`. It only translates events and does `tx.send`, with no file write and no spawn.
- diag.log shows every timeout as only these threads (plus `vr-remote-watch`) with `children []`, and the diag copy was restored.

## BASE-45 and grep
- BASE-45 kept. The `-` lines are:
  - the old single-read `seen_turn` body
  - the per-pump `before`
  - the renamed thread helper
  - one wrong comment

  No assertion was removed or loosened.
- `git diff 6f5bcd3 HEAD | grep -nE '\|\| true|&& false'` prints nothing (exit 1).

## Findings
1. [minor, pre-existing, outside this round] crates/vr-ide/tests/remote_guard.rs:1097 (`before` is taken after `leftovers()`).
   - Scenario: a thread of an earlier step's window (already closed) is in `before`. Its write under `<state>/team` can land during a later step that is or turns local. `own_team` then accepts it, because `local_from` is `Some` and the name is not in `team_remote`. The time-sampled design had this limit before P4-2g; this round does not widen it.
   - Fix, optional: keep every non-event thread a remote step left running in a Sweep-level set, and have the next local step wait for it with the same bound (fail closed).

## Rule check P4-2g fix round 1
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only remote_guard.rs, the 2 findings |
| BASE-3 | pass | r1/red.log, red-m3/m4/m5 |
| BASE-4 | pass | notes match the logs |
| BASE-10 | pass | gate.log 14/14 twice, guard exit 0 |
| BASE-16 | pass | reuses `children`, `threads`, `exited`, `step_in` |
| BASE-45 | pass | no assertion loosened; the exemption list grew by 2 exact names with diag proof |
| BASE-51 | pass | `restored` in m3/m4/m5/diag; keep == HEAD |
| USER-13 | pass | the wait, the pid union and the thread names are decided by code; a timeout fails closed |
| D125 | pass | no account or state store read |
