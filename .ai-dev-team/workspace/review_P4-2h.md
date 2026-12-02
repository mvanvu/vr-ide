# Review P4-2h (follow-up of review_P4-2g.md re-check finding 1)

Verdict: **APPROVED**

Scope: `git -C .claude/worktrees/p4-2h show HEAD` (2c0af91, remote_guard.rs only, +150/-3). Also read: 04_dev_P4-2h.md, qa-artifacts/P4-2h/{red,red-m1,diag,diag2,diag3,diag4,gate,guard2}.log, vr-server/src/conn.rs:1115-1130, and the thread-name list of crates/.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/tests/remote_guard.rs | read (whole diff) |

## Judgement
- **`keep_left` / `wait_left`.**
  - `keep_left` runs only for a step that ended remote or whose turn timed out. In both cases that step's `local_from` is `None`, so the next step's `leftovers()` is strict.
  - `wait_left` runs before `leftovers()` and before `make`, so no window exists during the wait. Each poll reads threads first, then children, and keeps a union of the pids, as `seen_turn` does.
  - After the wait, it marks the `<state>/team` names (`seen_team_remote`) and the children it saw (`pids_remote`) as remote. A name that lands during the wait is then never accepted by `own_team`. A spy line that lands during the wait is read by `leftovers()` while `local_from` is `None`.
- **Fail-closed bound.** Each step waits at most ANSWER. At the bound, whatever still runs stays kept and the step sets `local_from = None`, so a later write by it is reported. This holds.
- **`SERVER_THREADS`.** `vr-server-req` (conn.rs:1124) and `vr-watch` (vr-server watch.rs:294) are the only places in crates/ that use these names. Both are shorter than 15 bytes, so the match is truly exact, not a prefix. They are server-side code: their file work goes under the prefix and their spawns run under the server root. They are skipped only in `keep_left`, so `seen_turn` is unchanged. diag.log shows 57 timeouts that list only these two threads.
- **`host_threads`.** Only the harness uses it (`Sweep::window`, around `Host::serving`, before any window of the step exists). It holds the spare connection's reader, writer and heartbeat threads plus the in-process server's threads, as diag2 shows.
  - It is matched by thread id. Hiding a window thread would need that tid to be reused, which needs a pid wrap (pid_max 4194304). That is negligible.
  - These are connection-scoped product threads. They handle the wire only and do no local window work.
- **The 23-minute hang.** Its cause was server and connection threads that never end being kept forever, so every following step paid 5 s. That cause is fixed: diag3 shows home_overlap_sweep at 68 s with no timeout, and diag4 shows the whole binary at 191 s with one timeout, which is the intended 30 s git child. The general pattern is still open; see finding 1.
- **The new row.**
  - It is red on 74ab0f6 (red.log) and red with the `keep_left` call removed (red-m1.log, `restored`, cmp silent).
  - In both, `later` has no late.txt alarm. The only line in it is the `session.lock` alarm that the row does not check.
  - The row asserts its preconditions: the window stays remote, the name is absent after the remote step, and it lands in the local act.
- **BASE-45.** The 3 `-` lines are refactors that keep the same check (`thread_named`, `ended_remote`) or make it stricter (`|| !left_ended`). No assertion was removed or loosened.
- **Grep.** `git show HEAD | grep -nE '\|\| true|&& false'` prints nothing (exit 1). gate.log has 14/14 twice and guard exit 0.

## Findings
1. [minor] crates/vr-ide/tests/remote_guard.rs:1011-1036 (`wait_left`): a kept thread or child that never ends is waited for again, for the full ANSWER, at the start of every later step. The timeout also prints nothing.
   - Scenario: a future product thread that lives as long as a remote window (or a connection thread the harness does not record) is kept.
   - Every later step of the sweep then pays 5 s. With the hundreds of steps the sweeps run, that is the 23-minute run again.
   - Each such step also sets `local_from = None`, so the local window's own plugin download is reported as "started a local program: git clone". That result is fail closed but misleading, and finding the cause took three diag rounds with temporary `eprintln`.
   - Fix: remember the tids and pids that already ran into the bound, and do not wait for them again; while they still run, return false at once (still fail closed). Push one alarm naming them ("left running past the bound: <comm>/<pid>") so the cause shows in the test output.

Note (pre-existing, outside this task): red.log and red-m1.log both show a local window's `session.lock` reported as "local file of vr-ide's own folder created". The row does not check that line. If it also appears in green runs, it is a false alarm worth a separate look.

## Rule check P4-2h
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only remote_guard.rs, the one finding |
| BASE-3 | pass | red.log on 74ab0f6, red-m1.log under mutation |
| BASE-4 | pass | notes match the logs |
| BASE-10 | pass | gate.log 14/14 twice, guard exit 0 |
| BASE-16 | pass | reuses `threads`, `children`, `exited`, `event_thread`; `seen_remote` split, not copied |
| BASE-45 | pass | no assertion loosened |
| BASE-51 | pass | `restored`, cmp silent, in red-m1 and the diag logs |
| USER-13 | pass | what is kept, the wait and the fail-closed outcome are decided by code |
| D125 | pass | no account or state store read |

---

# Re-review P4-2h quick pass (a6da712, finding 1 re-graded major)

Verdict: **APPROVED**

Scope: `git show HEAD` (a6da712, remote_guard.rs only). Also read: the "Quick pass and merge check" section of 04_dev_P4-2h.md, and qa-artifacts/P4-2h/merge/{red,red-m2,check}.log. `merge/remote_guard.rs.keep` is byte-identical to HEAD, and `git diff master...HEAD --name-only` lists only remote_guard.rs.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/tests/remote_guard.rs | read (whole commit diff) |

## Finding 1: fixed
- **The wait.** `wait_left` waits only while a kept item that has not run into the bound before (`fresh`) still runs. If only items that already outlived the bound remain, it breaks after the first poll.
- **Still fails closed.**
  - `done` is computed from all kept items, so while an item that outlived the bound runs, every step returns false and sets `local_from = None`. A write or spawn from that item is therefore reported.
  - A new kept item, and any child that appears during the wait, is fresh and still gets the full ANSWER wait.
  - When an outlived item ends between steps, the next `wait_left` drops it and only then calls `seen_team_remote`. Its last writes count as remote, and the previous step's `local_from` was `None`, so its spy lines are reported by `leftovers()`.
- **Nothing new passes unreported.** The change only adds alarms. Each item that first outlives the bound is reported once with its comm and id, and the strict check stays in place for as long as it runs. The only theoretical gap is pid or tid reuse matching an old outlived id. That needs a wrap of pid_max (4194304), and even then the step still fails closed; it only loses the name line.
- **The new test.** It is red on 65b2670 (merge/red.log: "the second step does not wait again: 5.18 s") and under the mutation that ignores the outlived set (merge/red-m2.log: 5.12 s, `restored`, cmp silent). The tests run on the merge are green:

  | Run | Result |
  |---|---|
  | lib | 2461 passed |
  | remote_guard run 1 | 15/15, 236 s |
  | remote_guard run 2 | 15/15, 208 s |
  | no_vr_team | 2/2 |
  | guard | exit 0 |
- **BASE-45 is kept.** The removed lines are the old signature, the early return and the break condition, each replaced by a stricter rule plus an alarm. No assertion was loosened. The "local later" row now also carries one "left running past the bound" line for its 30 s child; nothing asserts on it.
- **Grep.** `git show HEAD | grep -nE '\|\| true|&& false'` prints nothing (exit 1), and check.log's grep on the added lines exits 1.

No findings.
