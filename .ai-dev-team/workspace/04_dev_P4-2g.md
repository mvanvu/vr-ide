# Dev notes P4-2g (follow-up of P4-2a, test-only)

Task: review_P4-2a_mergefix3.md finding 1 + the spy note, in crates/vr-ide/tests/remote_guard.rs only (D134). Worktree .claude/worktrees/p4-2g (branch team/p4-2g from master 1d5d8ec), target-p4-2g. Logs and scripts: qa-artifacts/P4-2g/.

Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, Agent (not used), Artifact (not used), SubagentHandback.

## Progress
- read review finding 1 + note, 04_dev_P4-2a.md round 3, D134; copy of the file before: qa-artifacts/P4-2g/remote_guard.rs.before; disk 38 GB free
- new rows written against the old harness (copy: remote_guard.rs.rows-on-old); red run started (red0.log)
- red0.log: first rows inside the alarms test; the not-waited git row passed on the old harness (disconnect slower than the 240 ms hold) and the pid row masked the rest → rows moved to a new test that collects every miss, hold = ANSWER/5 (1 s), each row asserts its write lands after the act; red1.log started
- red1.log: all 3 rows red on the old harness (git not waited for: only the /bin/sh child alarm, no git fetch line; local later: only the earlier step's alarm; team by a late thread: [] []); pre_exec hold dropped because std's spawn waits for exec; copy remote_guard.rs.rows-on-old
- fix written (pids_remote + plugin_child by pid, seen_turn wait for children/threads bounded by ANSWER, same rule after each SETTLE pump, fail closed on timeout, spy comment); green1.log started
- green1.log: new test + alarms + late effects green; copy of the fixed file: remote_guard.rs.keep; mutation M1 (no wait in seen_turn) next
- red-m1.log (no wait) red: rows 1 and 3, restored; red-m2.log (pid rule ignored) red: row 2, restored; fmt --check clean; gate.sh started → gate.log
- gate.log: remote_guard 12/14 twice: home_overlap_sweep (:1657) and sweep_every_registered_command (:1295) red both runs; clippy+fmt exit 0; diff grep empty. Investigating (diag.log)
- diag.log: the home sweep's remote.disconnect step (tab open → dialog answered in a pump) reported the local window's own plugin download: the optional pump hardening sampled after the pump that turned local, and that pump also runs the local window's first poll. Decision: drop the pump hardening, keep the act-level wait; focused.log started
- focused.log: still red with the pump hardening removed → real cause: diag2.log (temporary eprintln, restored with cp + cmp) shows the turn wait timing out on 2 new 'vr-remote-watch' threads (vr-remote watch stream, lives with the Host), so the step fell to fail closed and reported the local download. Fix: the wait skips threads whose comm is vr-remote-watch (connection threads); pump hardening put back; focused2.log started
- focused2.log: new test 3.0 s, home_overlap_sweep, sweep_every_registered_command, alarms test green; final copy remote_guard.rs.keep; mutations rerun on the final file (red-m1b, red-m2b)
- 'reported once' assert of the thread row turned into a collected miss (same condition) so one run prints every row; red-m1b.log (no wait) rows 1 + 3 red, restored; red-m2b.log (pid rule ignored) row 2 red, restored; gate2.log started
- gate2.log: remote_guard whole binary 14/14 twice (180.6 s, 131.9 s); fmt + clippy exit 0; diff grep empty (exit 1). target-p4-2g removed (cargo clean, 5.1 GiB). Nothing running

## Fixes
| # | Item | Fix | Red proof |
|---|---|---|---|
| 1 | an act that began remote and ended local was sampled before what it left running wrote anything | `Sweep::seen_turn`: before any pump, records the live local `children()` pids (not under the server root) and waits, bounded by ANSWER, until each has exited (gone or zombie, `/proc/<pid>/stat`) and every thread started during the act has ended, then calls `seen_remote`. If something still runs at the bound the step exempts nothing (`local_from` = None, fail closed). `seen_remote` now also keeps the pids it saw (`pids_remote`); `plugin_child` exempts only a pid never seen while a window was remote. The same rule runs after each SETTLE `pump` (a pump that begins remote and ends local waits, then samples; one that ends remote samples) | new test `remote_guard_reports_what_a_window_left_running_when_it_turned_local`, row "git not waited for" (`/bin/sh -c '/bin/sleep 1; exec git fetch'` in `<state>/team`, not waited for, then `remote.disconnect`; the row asserts the spy line was not there when the act returned): red on the old harness (red1.log) and with the wait removed (red-m1b.log); row "local later" (a `git` child (sleep with argv0 git) from a remote step, still running in a later local step): red on the old harness (red1.log) and with the pid rule removed (red-m2b.log) |
| 2 | a `<state>/team` name a remote-window thread writes just after the sample | closed the same way: the turn wait includes threads started during the act | row "team by a late thread" (Home layout; a thread writes `team/late.txt` 1 s later, the act disconnects; asserts the file was not there when the act returned): red on the old harness (red1.log: `[] []`) and with the wait removed (red-m1b.log) |
| 3 | spy comment | states the ~8 KiB one-write limit (dash's buffer, O_APPEND write kept whole) and that a longer line may tear and is then reported (fail closed) | comment only |

Decisions (user away):
- The wait skips threads whose `comm` is `vr-remote-watch` (vr-remote's watch stream threads `vr-remote-watch` / `vr-remote-watch-own`, cut to 15 bytes). They belong to the test's server connection (`Host`) and live as long as it does; without the skip the wait ran into the bound in the `remote.disconnect` steps with a tab open (diag2.log: `threads ["vr-remote-watch", "vr-remote-watch"]`), the step fell to fail closed and reported the local window's own plugin download (gate.log: home_overlap_sweep :1657, sweep_every_registered_command :1295). Residual: work done on such a thread after the sample is not waited for; those threads only carry server events.
- Timeout → fail closed (no exemption for the step), not an extra alarm: a slow spy under load still gets reported through its line, never exempted.
- The pre_exec delay first tried for the red row does not work: std's `spawn` waits for the exec, so the hold ran inside the act (red1 first try: "the spy line lands after the act returned" failed). Replaced with a shell by absolute path that execs git after the hold.
- The rows live in a new test that collects each row's miss and asserts once, so one red run shows every row (the first attempt inside the alarms test stopped at the first red row, red0.log). The thread row's "reported once" check is one of the collected misses (same condition, still fails the test).

## Files changed
crates/vr-ide/tests/remote_guard.rs (+218/−17). No production code.

## Commands (trimmed)
- old harness + new rows (red1.log): `rows that missed: git not waited for: ["git not waited for: a local child process: pid …: /bin/sh -c /bin/sleep 1; exec git fetch"] [] / local later: ["after remote git child: a local child process: pid …: git 30"] [] / team by a late thread: [] []`
- red-m1b.log (wait removed): rows "git not waited for" and "team by a late thread" missed; `restored`
- red-m2b.log (pid rule removed): row "local later" missed; `restored`
- focused2.log: new test `ok. 1 passed … 3.04s`; home_overlap_sweep `ok … 64.88s`; sweep_every_registered_command `ok … 47.39s`; alarms test `ok … 13.54s`
- gate2.log run 1: `test result: ok. 14 passed; 0 failed; … finished in 180.62s`; run 2: `test result: ok. 14 passed; 0 failed; … finished in 131.90s`
- `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`: `guard exit 0`
- `git diff | grep -nE '\|\| true|&& false'`: empty (`grep exit 1`)

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only remote_guard.rs; finding 1 (+ hardening) and the note |
| BASE-3 | pass | red1.log on the old harness; red-m1b / red-m2b on the final file |
| BASE-4 | pass | real output above |
| BASE-5 | pass | every cargo build/test through run-heavy.sh (fmt --check alone run directly, light) |
| BASE-6 | pass | English why-comments only |
| BASE-10 | pass | touched tests, then remote_guard whole binary x2 + guard as written |
| BASE-14 | pass | long runs in background, turn ended, resumed on notice; no polling |
| BASE-15 | pass | stopped nothing of others; waited for busy run-heavy slots |
| BASE-16 | pass | reused `children`, `threads`, `seen_remote`, `step`, `step_in`, `local_app`, `has` |
| BASE-17 | pass | nothing installed |
| BASE-19 | pass | progress lines above |
| BASE-22 | pass | new test keeps the `remote_guard_` prefix |
| BASE-25 | pass | guard run exactly as written, exit 0 |
| BASE-45 | pass | `-` lines are one comment, the `plugin_child` signature/body (now stricter: adds the pid check) and the sampling `if`s (replaced by the same rule plus the wait); no assertion removed or loosened; the thread row's extra check is a collected miss that still fails the test |
| BASE-51 | pass | mutations on a copy: remote_guard.rs.keep, cp back, `cmp` then "restored" in red-m1b/red-m2b/diag2 logs |
| BASE-54 | pass | builds only in target-p4-2g; removed at the end |
| COST-1, COST-3, COST-9 | pass | run-heavy; no polling; nothing left running |
| COST-8 | pass | code and mutations with Edit only; no `cd` in my commands outside scripts and one `cargo fmt`/`cargo clean` call in the worktree, no `rm -rf`, no load generators |
| COST-13 | pass | logs/scripts in qa-artifacts/P4-2g |
| D125 | pass | nothing under the accounts store, ~/.claude or ~/.ssh read or listed; run-heavy.sh only run |
| USER-13 | pass | "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user": what the harness exempts is decided by code (spy-log index sampled after the turn wait, pids seen while remote, `/proc` state, thread set, program and folder); the timeout falls to fail closed by code, nothing left to a model or a person |

n-a: BASE-2 (no contract), BASE-7 (no commit), BASE-8 (no dependency), BASE-9, BASE-21 (no input boundary, no secrets), BASE-20 (nothing removed).

Nothing left running.

## Fix round 1
Task: review_P4-2g.md findings 1 and 2 (both major), remote_guard.rs only, on 6f5bcd3. Logs: qa-artifacts/P4-2g/r1/.
Progress:
- read the review; found no product path that turns a window local inside a background pass (dialog answers come only from `handle_key`/`handle_mouse`, app.rs:1712/1878; `background_pass` runs no command) → decision: a self-test seam `Sweep::in_pump` (a fn run once inside the first settle pump) for the pump-turn row
- rows written first on the 6f5bcd3 harness (+ seam): "git from a thread", "team by a thread of make", "team then a turn in a pump" (copy r1/remote_guard.rs.rows-on-6f5bcd3); cold build + red run started (r1/red.log)
- red.log: the 3 new rows red on the 6f5bcd3 harness (git from a thread: only the /bin/sh child alarm; make and pump rows: [] []); old rows green. Fix written (child list re-read per poll as a union, threads read first; before = threads() at the start of step_in, one set for every after); copy r1/remote_guard.rs.keep; diag run of the whole binary next (temporary eprintln on timeout)
- r1/diag.log (temporary eprintln on a copy, restored with cp + cmp): with before taken ahead of make, 2 sweeps red (home_overlap :1703, registered_command :1341: the local download reported after a fail-closed timeout); every timeout lists only new threads 'notify-rs inoti' / 'notify-rs debou' (notify's 'notify-rs inotify loop' and 'notify-rs debouncer loop' behind vr-core's Watcher, whose handler only sends events on a channel, vr-core/src/watch.rs:147) plus 'vr-remote-watch', children []. Exempted by exact comm in EVENT_THREADS; focused run next (r1/green.log)
- r1/green.log: new test, home_overlap_sweep, sweep_every_registered_command, alarms test green; red-m3 (child list read once) → 'git from a thread' red; red-m4 (before taken after make) → 'team by a thread of make' red; red-m5 (fresh thread set per pump) → 'team then a turn in a pump' red; each restored (cp + cmp); gate started (r1/gate.log)
- r1/gate.log: remote_guard whole binary 14/14 twice (170.3 s, 137.1 s); fmt + clippy exit 0; diff grep empty (exit 1). target-p4-2g removed (cargo clean, 5.1 GiB). Nothing running

### Fixes (round 1)
| # | Finding | Fix | Red proof (rows written first, red on 6f5bcd3: r1/red.log; then one mutation of the fixed file each, restored with cp + cmp) |
|---|---|---|---|
| 1 | `seen_turn` read the child list once, before the wait | `ended()` reads the threads first, then `children()` on every poll, keeps the union of every pid seen, and requires each to have exited (or to run beneath the server root now) | row "git from a thread" (a thread of the remote window sleeps 1 s, spawns `/bin/sh -c '/bin/sleep 1; exec git fetch'` in `<state>/team`, ends; act disconnects; asserts the child did not exist when the act returned): red on 6f5bcd3 and with the list read once (r1/red-m3.log) |
| 2 | `before` taken after `make`/`draw`, and again before each pump | one `before = threads()` at the start of `step_in`, before `make`; every `after` (act and each pump) uses it | row "team by a thread of make" (make starts a thread writing `team/make.txt` 1 s later; act disconnects): red on 6f5bcd3 and with `before` taken after make (r1/red-m4.log). Row "team then a turn in a pump" (act starts a thread writing `team/pump.txt` 1 s later, window stays remote; the first settle pump turns it local): red on 6f5bcd3 and with a fresh set per pump (r1/red-m5.log) |

Decisions (user away):
- No product path turns a window local inside a background pass today (dialog answers only from `handle_key`/`handle_mouse`, app.rs:1712/1878; `event_loop::background_pass` runs no command). The pump-turn row therefore uses a self-test seam: `Sweep::in_pump: Cell<Option<fn(&mut App)>>`, run once right after the first settle pump, between that pump's `began` and its `after`. The product sweeps never set it. The old comment "(a dialog answer)" was wrong and is replaced.
- With `before` taken ahead of `make`, the sweeps ran into the bound on the window's file watcher threads (r1/diag.log, temporary eprintln on a copy, restored): every timeout listed only the new threads `notify-rs inoti` and `notify-rs debou` (notify's `notify-rs inotify loop` / `notify-rs debouncer loop`, notify source :425 and :1309), plus `vr-remote-watch`, with children []. The debouncer's handler is vr-core's `deliver` (crates/vr-core/src/watch.rs:147), which only sends events on a channel. Exempted by exact `comm` in `EVENT_THREADS` (`connection_thread` → `event_thread`). Nothing else ran into the bound in the gate (both runs 14/14, no fail-closed download alarm).

### Files changed (round 1)
crates/vr-ide/tests/remote_guard.rs (vs 6f5bcd3: +149/−31). No production code. Unstaged.

### Commands (trimmed, round 1)
- r1/red.log (rows on 6f5bcd3): `rows that missed: git from a thread: ["git from a thread: a local child process: pid …: /bin/sh -c /bin/sleep 1; exec git fetch"] [] / team by a thread of make: [] [] / team then a turn in a pump: [] []`
- r1/red-m3.log: `git from a thread` missed; `restored`. r1/red-m4.log: `team by a thread of make: [] []`; `restored`. r1/red-m5.log: `team then a turn in a pump: [] []`; `restored`
- r1/green.log: new test `ok … 8.71s`, home_overlap_sweep `ok … 47.12s`, sweep_every_registered_command `ok … 35.40s`, alarms test `ok … 6.13s`
- r1/gate.log: run 1 `test result: ok. 14 passed; 0 failed; … 170.27s`; run 2 `test result: ok. 14 passed; 0 failed; … 137.12s`; `guard exit 0`; `grep exit 1` (empty)

### Rule compliance (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only remote_guard.rs; the 2 review findings |
| BASE-3 | pass | rows red first on 6f5bcd3 (r1/red.log); red-m3/m4/m5 one per fix part |
| BASE-4 | pass | real output above |
| BASE-5 | pass | every cargo build/test/clippy through run-heavy.sh |
| BASE-6 | pass | English why-comments only |
| BASE-10 | pass | touched tests + both sweeps, then remote_guard x2 + guard as written |
| BASE-14 | pass | long runs in background, turn ended, resumed on notice |
| BASE-15 | pass | stopped nothing of others |
| BASE-16 | pass | reused `children`, `threads`, `exited`, `seen_remote`, `step_in`, `local_app` |
| BASE-19 | pass | progress lines above |
| BASE-25 | pass | guard as written, exit 0 |
| BASE-45 | pass | `-` lines: the old `seen_turn` body (one list read, narrower wait), the per-pump `before`, the thread-name helper (renamed, list grown by 2 exact names with diag proof) and one wrong comment; no assertion removed or loosened; 3 rows added |
| BASE-51 | pass | r1/remote_guard.rs.keep, cp back + `cmp` → "restored" in red-m3/m4/m5 and diag logs |
| BASE-54 | pass | builds only in target-p4-2g; removed at the end |
| COST-1, COST-3, COST-9 | pass | run-heavy; no polling; nothing running |
| COST-8 | pass | Edit only for code and mutations; no `rm -rf`, no load generators |
| COST-13 | pass | logs in qa-artifacts/P4-2g/r1 |
| D125 | pass | nothing under the accounts store, ~/.claude or ~/.ssh read or listed (the notify thread names were read from ~/.cargo/registry) |
| USER-13 | pass | "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user": the wait, the union of pids, the thread set and the exempt thread names are decided by code; a timeout fails closed by code |

n-a: BASE-2, BASE-7, BASE-8, BASE-9, BASE-17, BASE-20, BASE-21, BASE-22 (no new test function this round).

Nothing left running.

## Merge check

Result: MERGE_OK (worktree p4-2g, target-p4-2g, master with P4-2c merged). Logs: .ai-dev-team/workspace/qa-artifacts/P4-2g/merge/

- changed.txt: crates/vr-ide/tests/remote_guard.rs (only file)
- cargo fmt --all --check: pass (exit 0)
- cargo clippy --workspace --all-targets -D warnings: pass (Finished, no warnings)
- cargo test -p vr-ide --lib: 2439 passed, 0 failed, 13 ignored (incl. auto_clear handoff test)
- cargo test -p vr-ide --test remote_guard: 14 passed, 0 failed
- cargo test -p vr-ide --test no_vr_team: 2 passed, 0 failed
- No failures, so no reruns or flake allowances used. Free disk after: 36 GB. Nothing left running. No code changed, nothing committed.
