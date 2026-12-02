# Dev notes P4-2h (follow-up of review_P4-2g.md re-check finding 1, test-only)

Task: a thread (or child pid) an earlier remote step left running must be waited for by the next step that is or turns local. Only crates/vr-ide/tests/remote_guard.rs. Worktree .claude/worktrees/p4-2h (branch team/p4-2h from master 74ab0f6), target-p4-2h. Logs: qa-artifacts/P4-2h/.

Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, Agent (not used), Artifact (not used), SubagentHandback.

## Progress
- read review_P4-2g.md re-check finding 1 and 04_dev_P4-2g.md; disk 41 GB free
- row "local after a remote thread" written on the 74ab0f6 harness (copy qa-artifacts/P4-2h/remote_guard.rs.row-on-74ab0f6); cold build + red run started (red.log); fix drafted on a copy (remote_guard.rs.fix) meanwhile, so the red build reads the old harness
- red.log: the new row red on 74ab0f6 (`local after a remote thread: [] [...session.lock] []`, no late.txt alarm; preconditions held: window stayed remote, name absent after step 1, landed in step 2's act); fix copied in (cp of the Edit-made draft), fmt --check fixed by hand; whole binary run started (green.log)
- green.log ran 23 min (leader flagged it); stopped by my task id (TaskStop), nothing left (pgrep target-p4-2h: only the check itself). Cause suspected: each wait is bounded by ANSWER, but a long-lived non-event thread is kept as "left running" forever, so every later step pays 5 s. Diag: temporary eprintln on timeout (copy remote_guard.rs.keep), home_overlap_sweep alone under `timeout 300` (diag.log)
- diag.log: hit the 300 s cap; 57 timeouts, each listing only `vr-server-req` + `vr-watch` (the in-process test server's request handler and watch pump, vr-server/src/conn.rs:1124, watch.rs:294; they live with the Host), pids []. Copy restored (cp + cmp silent). Fix: `SERVER_THREADS` skipped by exact comm in `keep_left` only (seen_turn unchanged); new keep copy; diag eprintln put back on top
- row.log (new test alone, diag on): `ok … 17.85s`; one timeout only, the intended 30 s `git` child of "remote git child" (fail closed). Home sweep alone with diag started (diag2.log, 300 s cap)
- diag2.log: hit the cap again; 46 timeouts from `remote.retry` on, all listing connection threads (`vr-remote-reade/write/heart`, `vr-server-reade/write`) and unnamed ones carrying the test thread's comm: the spare Host that `Sweep::window` makes inside `make` (after `before`). Restored (cp + cmp silent). Fix: `Sweep::host_threads` = threads started by `Host::serving` in `Sweep::window` (no window exists then), skipped in `keep_left`; new keep copy; diag on top; diag3.log started
- diag3.log: home_overlap_sweep `ok … 68.40s`, no DIAG line. Whole binary with diag under `timeout 600` started (diag4.log)
- diag4.log: whole binary `ok. 14 passed … 191.73s`; one DIAG line only, the intended 30 s `git` child. Restored (cp + cmp silent)
- red-m1.log (mutation: `keep_left` call removed): `local after a remote thread` missed, `FAILED … 8.76s`; restored (cp + cmp silent). gate.sh started (gate.log)
- gate.log: remote_guard 14/14 twice (200.07 s, 188.68 s); guard exit 0; diff grep exit 1 (empty). Then one comment fix (left_threads doc), fmt --check clean, clippy -D warnings `Finished` (guard2.log); final diff grep count 0. target-p4-2h removed (cargo clean, 5.1 GiB). Disk 27 GB free. Nothing running

## Fix
| Item | Fix | Red proof |
|---|---|---|
| review_P4-2g.md re-check finding 1: a thread an earlier remote step left running is in the next step's `before`, so its write under `<state>/team` during a local step was accepted by `own_team` | `Sweep::keep_left` (after `close`, for a step that ended remote or whose turn outlived `seen_turn`): keeps the threads not in `before` (except `EVENT_THREADS`, `SERVER_THREADS`, `host_threads`) and the live local children not under the server root. `Sweep::wait_left` (start of every step, before the previous step's leftovers are read and before `make`): waits for them bounded by ANSWER. Each poll reads threads first, then children (a union, like `seen_turn`). Then it counts the `<state>/team` names (`seen_team_remote`, split out of `seen_remote`) and the children it saw as remote. At the bound it fails closed: what still runs stays kept, and the step sets `local_from = None` | new row "local after a remote thread" in `remote_guard_reports_what_a_window_left_running_when_it_turned_local`: red on 74ab0f6 (red.log) and with the `keep_left` call removed (red-m1.log, restored) |

Decisions (user away):
- The wait runs at the start of every step that follows leftovers, not only of local ones. Whether a step's window is local is known only after `make`, and once a local window exists its own writes could no longer be told apart from the leftovers'. A remote step only pays the wait, and it exempts nothing anyway.
- Carry only from steps that ended remote, or whose turn timed out. For a turn that `seen_turn` saw end, what the remote part started was already waited for, and later threads belong to the local window. So the previous step's `local_from` is always `None` when anything was kept, and the leftovers read is strict.
- `SERVER_THREADS` = exact comm `vr-server-req`, `vr-watch`. These are the in-process test server's request handlers and watch pump (vr-server/src/conn.rs:1124, vr-server/src/watch.rs:294). They live with the Host, and their file work goes under the server prefix. Proof: diag.log showed 57 bound timeouts listing only these two. They are skipped only in `keep_left`; `seen_turn` and `EVENT_THREADS` are unchanged.
- `host_threads`: the threads that `Host::serving` starts inside `Sweep::window` for a spare connection. Proof: diag2.log showed 46 timeouts listing the connection threads plus unnamed ones carrying the test thread's comm. They are recorded by thread id at creation, with no name list. No window of the step exists at that moment.

## Files changed
crates/vr-ide/tests/remote_guard.rs (+150/−3). No production code. Unstaged.

## Commands (trimmed)
- red.log (row on 74ab0f6): `rows that missed: local after a remote thread: [] ["local after a remote thread: … created …/.local/state/vr-ide/session.lock"] []`, `FAILED … 19.56s` (no late.txt alarm; the session.lock line is pre-existing local-window behaviour, not this row's check)
- green.log first try: ran 23 min (unbounded in total: 5 s per step from carried Host/server threads); stopped by task id
- diag.log, diag2.log: per-step timeouts (threads listed above); diag3.log: home_overlap_sweep `ok … 68.40s`, no timeout; diag4.log: whole binary `ok. 14 passed … 191.73s`, only the intended 30 s child timeout. Each diag copy restored, cmp silent
- row.log: new test alone `ok … 17.85s`
- red-m1.log: `local after a remote thread` missed, `FAILED … 8.76s`, `restored (cp remote_guard.rs.keep, cmp silent)`
- gate.log: `test result: ok. 14 passed; 0 failed; … 200.07s` / `… 188.68s`; `guard exit 0`; `grep exit 1`

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only remote_guard.rs; only the finding |
| BASE-3 | pass | row red on 74ab0f6 (red.log) and under mutation (red-m1.log) |
| BASE-4 | pass | real output above |
| BASE-5 | pass | every cargo test/clippy through run-heavy.sh; fmt --check directly (light) |
| BASE-6 | pass | English why-comments only |
| BASE-10 | pass | new test alone, home sweep, then remote_guard x2 + guard as written |
| BASE-14 | pass | long runs in background, turn ended, resumed on notice; no polling |
| BASE-15 | pass | stopped only my own run, by task id |
| BASE-16 | pass | reused `threads`, `children`, `exited`, `event_thread`, `seen_remote` (split), `on_server` |
| BASE-19 | pass | progress lines above |
| BASE-25 | pass | guard run as written, with --manifest-path, exit 0 |
| BASE-45 | pass | the 3 `-` lines: the `EVENT_THREADS` match moved into `thread_named` (same check); `if app.is_remote()` became `ended_remote` (same value); `!turn_seen` became `!turn_seen \|\| !left_ended` (stricter). No assertion removed or loosened; new exemptions apply only to the new leftover set |
| BASE-51 | pass | mutation and diags on the file with remote_guard.rs.keep, cp back, cmp silent |
| BASE-54 | pass | builds only in target-p4-2h; removed at the end |
| COST-1, COST-3, COST-9 | pass | run-heavy; caps (`timeout`) on diag runs; nothing left running |
| COST-8 | pass | code by Edit/Write (the fix was drafted by Edit on a copy, then cp'd in while the red build ran); no cd in commands, no heredoc, no `;` chain, no pipe (the diff grep ran inside gate.sh, the final one on a saved diff); no rm -rf; no cargo fmt write |
| COST-13 | pass | logs in qa-artifacts/P4-2h |
| D125 | pass | nothing under the accounts store, ~/.claude or ~/.ssh read or listed; run-heavy.sh only run |
| USER-13 | pass | "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user": what is kept, how long to wait, and the fail-closed outcome at the bound are decided by code (thread ids, /proc state, exact comm, thread ids recorded at Host creation) |

n-a: BASE-2, BASE-7 (no commit), BASE-8, BASE-9, BASE-17, BASE-20, BASE-21, BASE-22 (no new test function).

Nothing left running.

## Quick pass and merge check
Task: review_P4-2h.md minor 1 (`wait_left` waits again every step for what never ends, silently) on 65b2670 (2c0af91 + master 52c8ac3 merged), then the merge check. Logs: qa-artifacts/P4-2h/merge/.
Progress:
- read the review finding; HEAD 65b2670, tree clean; disk 31 GB free
- new test `remote_guard_waits_once_for_what_outlives_the_bound` written on 65b2670 (copy merge/remote_guard.rs.test-on-65b2670); cold build + red run started (merge/red.log); fix drafted by Edit on a copy (merge/remote_guard.rs.fix) meanwhile
- merge/red.log (test on 65b2670): `the second step does not wait again: 5.176803803s`, FAILED 11.21 s. Fix copied in; fmt --check clean
- merge/green.log: new test + left-running test `ok. 2 passed … 19.41s`; keep copy merge/remote_guard.rs.keep
- merge/red-m2.log (mutation: the wait ignores the outlived set): `the second step does not wait again: 5.11991804s`, FAILED; restored (cp + cmp silent)
- merge/changed.txt saved; merge/check.sh started (merge/check.log)
- merge/check.log: all green (below). target-p4-2h removed (cargo clean, 6.5 GiB). Disk 35 GB free. Nothing running

Result: **MERGE_OK**

### Fix (quick pass)
| Item | Fix | Red proof |
|---|---|---|
| review_P4-2h.md minor 1: a kept thread or child that never ends was waited for again, for ANSWER, at every later step, and silently | New sets `Sweep::outlived_threads` / `outlived_pids` remember what already ran into the bound. `wait_left(label)` waits only while something not yet in those sets still runs; if only outlived items run, it breaks at the first poll and returns false (fail closed). Items that first outlive the bound are reported once each: `"<step>: left running past the bound: <comm>/<tid or pid>"` (`comm_at` helper). `step_in` appends those alarms to the step's report | new test `remote_guard_waits_once_for_what_outlives_the_bound`. A remote step leaves the thread `rg-never-ends`. Asserts: the next step takes ≥ ANSWER and reports it by name; the step after takes < ANSWER and does not report it again; the final check does not report it. Red on 65b2670 (merge/red.log: `the second step does not wait again: 5.176803803s`) and with the wait ignoring the outlived set (merge/red-m2.log: `… 5.11991804s`, restored, cmp silent) |

Decision (user away): an outlived item that is still running keeps the step fail closed. It is not waited for and not reported again. Effect on existing rows: "local later" (the 30 s `git` child) now also carries one "left running past the bound" alarm for that child (not asserted on); its own check is unchanged and still passes.

### Merge check (65b2670 + the unstaged quick-pass fix)
- merge/changed.txt (`git diff master...HEAD --name-only`): `crates/vr-ide/tests/remote_guard.rs`
- `cargo test -p vr-ide --lib`: `ok. 2461 passed; 0 failed; 13 ignored … 78.80s`
- `--test remote_guard` run 1: `ok. 15 passed; 0 failed … 236.13s`; run 2: `ok. 15 passed; 0 failed … 208.05s`
- `--test no_vr_team`: `ok. 2 passed; 0 failed … 0.38s`
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` (with --manifest-path): `guard exit 0`
- grep on added lines (`git diff -U0 master`, `^\+.*(\|\| true|&& false)`): `grep exit 1` (empty)
- No failure, no rerun. Unstaged diff: remote_guard.rs +90/−6

### Rule compliance (quick pass)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only remote_guard.rs; only the minor |
| BASE-3 | pass | merge/red.log on 65b2670; merge/red-m2.log mutation |
| BASE-4 | pass | real output above |
| BASE-5 | pass | every cargo test/clippy through run-heavy.sh |
| BASE-6 | pass | English why-comments only |
| BASE-10 | pass | the two touched tests, then the merge check set as asked |
| BASE-14 | pass | long runs in background, turn ended, resumed on notice |
| BASE-15 | pass | stopped nothing of others |
| BASE-16 | pass | reused `threads`, `children`, `exited`, `cwd_of`, `seen_team_remote`, `step`, `has` |
| BASE-19 | pass | progress lines above |
| BASE-22 | pass | new test keeps the `remote_guard_` prefix |
| BASE-25 | pass | guard as written, exit 0 |
| BASE-45 | pass | `-` lines: the `wait_left` doc line, signature, early `return true`, break condition and `done` return (replaced by the stricter rule plus an alarm), and the call site. No assertion removed or loosened |
| BASE-51 | pass | mutation on the file with merge/remote_guard.rs.keep, cp back, cmp silent, "restored" in red-m2.log |
| BASE-54 | pass | builds only in target-p4-2h; removed at the end |
| COST-1, COST-3, COST-9 | pass | run-heavy, `timeout` caps on single runs, no polling, nothing running |
| COST-8 | pass | code by Edit (fix drafted on a copy, then cp'd in); no cd, heredoc, pipe or `;` chain in commands (the grep pipe only inside check.sh, as allowed); no rm -rf; no cargo fmt write |
| COST-13 | pass | logs in qa-artifacts/P4-2h/merge |
| D125 | pass | nothing under the accounts store, ~/.claude or ~/.ssh read or listed |
| USER-13 | pass | "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user": which leftovers are waited for, which are skipped as already outlived, the fail-closed result and the alarm text are all decided by code |

n-a: BASE-2, BASE-7 (no commit), BASE-8, BASE-9, BASE-17, BASE-20, BASE-21.

Nothing left running.

