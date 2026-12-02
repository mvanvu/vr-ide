# Review P2-5 — orch heavy slots and watchdog (round 1)

Verdict: **CHANGES_REQUESTED**. The only blocking item is F1 (SEC-O8 does not cover the whole group when vr-ide is SIGKILLed). F1 can go in as a tracked rider on P2-0 (see the judgement below). If the leader records it that way, with SEC-O8 still open on the board, the rest of P2-5 can be approved. F2–F7 are minor or low.

Tools available to me: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
- crates/vr-ide/src/orch/heavy.rs — read
- crates/vr-ide/src/orch/watchdog.rs — read
- assets/team/vr-team/skills/project-profiling/references/run-heavy.sh — read (compatibility reference)
- 04_dev_P2-5.md, 02_tasks-p2.md row P2-5, 02_plan-p2.md (AC-O5, Process supervision), 02_threat-model-p2.md SEC-O7/O8 — read

Tests: `cargo test -p vr-ide --lib -- orch::heavy orch::watchdog` (target dir inside the worktree) gave 19 passed, 1 ignored (the helper), 0 failed.

## Findings

1. [security medium] watchdog.rs:111-130, heavy.rs:526 — SEC-O8: "SIGKILLed parent leaves no worker" holds only for the group leader. Heavy work survives with no limit.
   Scenario: vr-ide runs `cargo test` and is then SIGKILLed or OOM-killed (OOM is most likely exactly while heavy runs go). PDEATHSIG kills only `cargo`. The rustc and test-binary grandchildren are reparented to systemd/init. The kernel drops vr-ide's flock, so the slot counts as free and the next run starts on top of the orphans. A hung test binary then runs forever, because the wall limit lived in vr-ide's monitor thread. The script is stronger here: its `timeout` process survives the death of the shell and still kills the group. `sigkilled_parent_leaves_no_child` only proves the case for a single-process `sleep 300` leader.
   Judgement on the fixes:
   - `PR_SET_CHILD_SUBREAPER` on vr-ide does **not** fix this. When the subreaper itself dies, the orphans go to the next subreaper or init. It would also be harmful: orphans of embedded-terminal shells (`nohup x &`) would become vr-ide's children, which then needs a reap-all loop, and that loop would race this module's `waitid(WNOWAIT)` and `child.wait()` (ECHILD).
   - A shim is needed: vr-ide re-execs itself in a hidden mode, so no new binary. The shim leads the group and gets PDEATHSIG=SIGTERM (catchable), or polls a pidfd or pipe of the parent. It spawns the argv inside its own group. When the parent dies it sends `kill(-pgid, SIGKILL)`. It forwards the child's exit code (128+sig) and keeps the wall limit itself, which makes it as strong as `timeout`.
   - Timing: nothing can start a heavy run or a worker before P2-0 starts the MCP server. So this fits as a P2-0 rider (or its own row before P2-0 and P2-12a), with a test where a SIGKILLed helper parent leaves a forked `sleep 300 &` grandchild gone. Until then SEC-O8 counts as partly met for P2-5.

2. [minor] heavy.rs:356-369 — Log name `heavy-<pid>-<id>.log` with `create_new`, and logs are never removed.
   Scenario: the log dir persists. After a restart or reboot, vr-ide gets a pid it has had before, and the first `run` fails with EEXIST ("File exists"). The retry works only because `next` was already incremented. Logs also pile up without limit; the dev notes record a machine-wide ENOSPC.
   Fix: add a start timestamp or random suffix to the name (keep `create_new`), and give retention to the caller (P2-7/P2-0), for example keep the last N or prune when done.

3. [low] heavy.rs:482-485 — The owner file is written with `std::fs::write`, which follows symlinks, while the lock refuses them (`O_NOFOLLOW`).
   Scenario: in a shared `/tmp`, a planted `ai-dev-team-heavy.lock.owner` symlink makes vr-ide truncate and overwrite the target with the command line. `fs.protected_symlinks` normally blocks this across users, and the script has the same behaviour. The two paths are still inconsistent.
   Fix: open with `O_NOFOLLOW|O_CREAT|O_TRUNC`, mode 0644, as in `try_slot`.

4. [minor] heavy.rs:336-337 — `Heavy::run(cmd, None)` means no wall limit. `cfg.wall` (AI_DEV_TEAM_TIMEOUT) is never applied by `Heavy` itself.
   Scenario: a P2-7 caller that passes `None` (the obvious default) gets an unlimited run. That breaks SEC-O8's "a wall limit for every child" even though the user set AI_DEV_TEAM_TIMEOUT.
   Fix: apply `cfg.wall` inside `run` and keep an explicit override only. Alternatively, take a `WallLimit::{Default, None, After(d)}` parameter.

5. [minor] watchdog.rs:304-315 — If `waitid` fails with anything other than EINTR, `finish` returns before it untracks.
   Scenario: something else reaps the child (a future SIGCHLD=SIG_IGN or a reap-all loop, see F1), and `waitid` returns ECHILD. The entry stays in `tracked` after the pid has been reaped. A later `shutdown` or `tick` then signals `-pgid` for a number the kernel may have reused. This breaks the invariant in the module doc. It cannot happen today (no global reaper in the repo).
   Fix: on error, remove the entry under the lock without signalling, then return the error.

6. [minor] heavy.rs:115-118 — The default slot count uses `available_parallelism()` (cgroup quota aware). The script uses `nproc`, which honours `OMP_NUM_THREADS`/`OMP_THREAD_LIMIT` and ignores cgroup quotas.
   Scenario: with no local.md and no AI_DEV_TEAM_SLOTS, under `OMP_NUM_THREADS=16` or a CPU quota, the two sides compute different N. One side then uses `<lock>.2` while the other believes there is one slot, so more heavy runs execute at once than either intended. This happens only on the fallback path.
   Fix: run `nproc` (fallback `available_parallelism`), or document the difference. Related, uncertain: the script falls back to the `<lock>.d` mkdir lock when `flock(1)` is missing, and then the two sides do not exclude each other.

7. [minor] heavy.rs:600-617 — The "16 KiB tail" bound is in bytes before `from_utf8_lossy`. Binary or invalid output expands each bad byte to U+FFFD (3 bytes), so a status can carry up to about 48 KiB.
   Fix: cut again after the lossy conversion, at a char boundary of at most `TAIL_BYTES`.

Checked with no finding:
- Lock and owner format both ways: same path, `.N` and `.owner`, the same line format, and the same env rules for empty values.
- Stale owner: flock, plus a probe before reading the owner file, so pid reuse does not matter.
- `O_CLOEXEC` on the slot fd.
- Acquire → owner → spawn ordering, with the slot dropped on a spawn failure.
- Argv only, with no shell.
- `pre_exec` uses only setpriority, prctl and getppid; the errno is built without allocation; the getppid re-check covers a parent that dies before the prctl.
- PDEATHSIG per thread is respected, because the job thread forks and waits.
- WNOWAIT, then untrack plus group KILL, then reap: no signal can reach a reused pgid.
- Signals go only to tracked positive pids.
- TERM, then KILL after the grace; 75 at the wait limit, including wait=0; 127/126 when the program cannot start.
- Log file 0600, `create_new`, `NOFOLLOW`; directory 0700.
- Tests use a temp `AI_DEV_TEAM_LOCK` only.
- Note: when the KILL was needed, `timeout -k` makes the script exit 137, while vr-ide always reports 124. vr-ide's behaviour is the clearer one and matches the documented contract.

## Rule check P2-5
| Rule | Status | Evidence |
|---|---|---|
| BASE (scope, tests in module, notes) | pass | diff touches only heavy.rs and watchdog.rs; tests inside |
| BASE-15 own pids only | pass | signals only through Tracker on tracked pgids; tests signal only their own children |
| COST (heavy via wrapper, nothing left running) | pass | notes; tests clean up children |
| AC-O5 | pass | slots shared both ways (two script interop tests); handle, status and bounded wait; stall group kill |
| SEC-O7 | pass (scope) | typed argv, no shell, validated cwd; source policy left to tools.rs |
| SEC-O8 | fail (partial) | group, PDEATHSIG, wall limit, TERM→KILL and own pids are in place; group cleanup after a SIGKILLed parent is missing (F1) |
| Tests never take real slots | pass | every config and script run uses a tempdir lock |

## Round 1

Verdict: **APPROVED**. This rests on F1 being moved to P2-0 as a rider, with SEC-O8 still open on the board until then.

Diff: `git diff master...HEAD` (merge commit 513c4f4). Files read: orch/heavy.rs, orch/watchdog.rs, orch/mod.rs, orch/store.rs (only the D110 switch), plus run-heavy.sh on master.
Tests: `cargo test -p vr-ide --lib -- orch::store orch::heavy orch::watchdog` with CARGO_TARGET_DIR=<wt>/target-rev gave 51 passed, 1 ignored (the helper), 0 failed. target-rev was deleted afterwards.

| Finding | Status | Check |
|---|---|---|
| F2 log name / retention | fixed | name `heavy-<start ns>-<pid>-<id>.log` with create_new; `forget` deletes the log; `prune_logs(keep)` touches only regular `heavy-*.log` files and skips this instance's queued or running logs |
| F3 owner symlink | fixed | `write_owner`: O_NOFOLLOW, O_CREAT, O_TRUNC, mode 0644; a failed write is skipped |
| F4 run(None) unlimited | fixed | `WallLimit::{Default, Unlimited, After}`; Default = cfg.wall |
| F5 waitid error | fixed | the entry is removed under the lock with no signal; the ECHILD test checks that `kill()` is then false |
| F6 slot-count source | fixed | `nproc` gets the OMP_* values from the resolve env; available_parallelism only if nproc fails |
| F7 tail bound | fixed | cut again after `from_utf8_lossy` at a char boundary, so at most TAIL_BYTES |

USER-8 disk floor compared with run-heavy.sh on master:
- The check runs before any slot or lock is opened, and the exit is 75.
- `AI_DEV_TEAM_DISK_MIN_GB`: anything but digits gives 5.
- `AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST`: an empty value means the real check; a value that is not a number skips the check.
- Real free space: f_bavail·f_frsize/GiB, the same as `df -Pk` avail/1048576. Free space that cannot be read means no check.
- The refusal line is the same word for word, and the test compares it byte for byte with the script's stderr.
- The cwd stands in for the script's `$PWD`, which holds as long as the caller runs the script in the same directory.
- Remaining differences are only on the test-only variable (a negative or padded FOR_TEST value), which is not a finding.
- The unit-test configs pin FOR_TEST=100, so the machine's disk never decides a test.

D110:
- `orch::STATE_DIR = ".vr-team"`, in orch/mod.rs.
- store.rs: `TEAM_DIR = super::STATE_DIR`. No `.ai-dev-team` literal is left in orch apart from heavy.rs `LEGACY_STATE_DIR` (the migration fallback, read only while `.vr-team/` is missing).
- The lock name and the `AI_DEV_TEAM_*` env names are unchanged, as D110 requires.

New findings:
8. [minor, uncertain: depends on the log_dir P2-0/P2-7 choose] heavy.rs `prune_logs` — `busy` only knows this instance's jobs.
   Scenario: two vr-ide windows or instances share one log_dir. Instance A prunes and unlinks B's running log. B's `tail()` then opens the path, gets an error, and B's Done result has an empty tail.
   Fix: either make the log dir per instance (when the caller picks it), or skip logs whose `<pid>` field belongs to a live process other than our own, or logs modified within the wall limit.
9. [minor, tracked] local.md now comes from `.vr-team/` first, while the script on master reads only `.ai-dev-team/local.md`. In a migrated repo the slot counts then differ, so more heavy runs execute at once than intended. The developer noted this as a known gap. It closes when T8/D110 update the script. This repo has not migrated yet.

Neither finding blocks.

## Rule check P2-5 (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE | pass | changes stay in the assigned files (heavy, watchdog, the mod.rs const, the store.rs switch) |
| AC-O5 | pass | interop tests with the script still pass |
| SEC-O7 | pass (scope) | unchanged |
| SEC-O8 | partial | open; F1 is a P2-0 rider |
| USER-8 (heavy side) | pass | `low_disk_space_refuses_before_taking_a_slot` compared against the script |
| D110 | pass | STATE_DIR used by store.rs; legacy fallback tested |

## Post-merge fix

Verdict: **APPROVED**. Commit 179652e on team/p2-5-fix changes only orch/heavy.rs. I read the whole commit and run-heavy.sh on master.

How local.md is found, compared with the script on master (lines 31-36):
- Script: `.vr-team/local.md` in the cwd. If it is not a file, `<dirname of git common dir>/.vr-team/local.md`. No `.ai-dev-team` fallback.
- `local_md` / `local_md_at`: the same order, the same `is_file` test, the same main-worktree path. The legacy fallback is removed.
- This closes F9 from round 1.
- The D110 test now runs the script at every step: no file, a legacy file only, an empty `.vr-team/`, and `.vr-team/local.md`. Both sides agree each time.

The 2 s retry hides no real bug:
- The slot fd is opened through std `OpenOptions`, which always sets O_CLOEXEC.
- A child that another thread forks inside the same process shares the open file description, and so the flock, only until its execve closes it. Rust std always execs or exits after fork.
- In production that window is bounded at a few milliseconds, longer under load. Within it, the script or another vr-ide job sees the slot busy and tries again on the next 2 s poll.
- No command inherits the slot past its exec: no leak, no lost slot.
- The retry exists only in the test helper `settled_status`. It still requires every slot to read free and fails after 2 s. It is added only before the three "slot is free" assertions.

Nothing was weakened:
- No product logic changed apart from removing the fallback, which is required for parity with the script.
- No assertion was removed. The D110 test gained script comparisons.

No new findings.
