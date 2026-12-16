# TS3 PTY reading off the UI thread with output backpressure

Worktree: .worktrees/ts3 (branch team/ts3 from team/ux4 397f2282). Side fe, model opus.

## Progress
- base: `cargo check --workspace --all-targets` on the untouched worktree: EXIT 0 (1m01s).
- survey done (below).
- tests written (backpressure.rs, many_floods.rs), baseline run on the unchanged src: 1 red
  (reader priority), others green (characterisation of the existing reader design).
- code: resize takes the emulator through `term()`; reader lowers its own priority.
- A/B flood throughput old vs new src (no regression), final related run green.

## Summary
- Files changed:
  - crates/vr-term/src/terminal.rs — `READER_NICE` (10) + `lower_own_priority()` called first
    in `read_loop`; `resize_with_pixels` takes the emulator through `Terminal::term()` (the
    snapshot-priority path the reader steps aside for) instead of the bare lock; module doc
    names the reader's priority and its backpressure.
  - crates/vr-term/tests/backpressure.rs (new), crates/vr-term/tests/many_floods.rs (new).
  - crates/vr-term/tests/common/mod.rs — `rss_kb` moved here from flood.rs (shared by flood.rs
    and many_floods.rs); crates/vr-term/tests/flood.rs uses it.
- No call-site change outside vr-term: the public API is unchanged; commands/terminal.rs,
  keymap and settings untouched.
- Tests added:
  - backpressure.rs::typed_keys_reach_a_flooding_program_within_a_frame_budget — `yes` floods,
    a typed line reaches the program (file written by `read`) < 250 ms, `write()` < 5 ms,
    snapshots < 250 ms, the flood's end and `stty size` show.
  - backpressure.rs::resizing_during_a_flood_returns_promptly_and_reaches_the_program — 20
    resizes during a flood, each < 250 ms, grid size follows, program sees the last size.
  - backpressure.rs::selection_and_scrolling_keep_working_while_output_floods_in — a line
    selection held through 1.5 s of flood with snapshot / selection_text / scroll calls each
    round (no deadlock, each call < 250 ms), selection text unchanged.
  - backpressure.rs::a_child_killed_by_a_signal_shows_its_last_output_and_its_exit — SEGV, KILL,
    ABRT: `Exited(128+n)`, last output on screen, write → `Closed`, resize / select / scroll on
    the ended view do not panic.
  - backpressure.rs::the_last_bytes_of_a_flood_show_when_the_child_dies_right_after — 4 MiB
    flood, `TAIL-MARK`, SIGKILL: the mark and the flood's last line show.
  - backpressure.rs::reader_threads_run_below_the_priority_of_the_thread_that_started_them.
  - many_floods.rs::a_quiet_terminal_stays_responsive_beside_many_floods_and_memory_stays_bounded
    — 6 `yes` terminals + one echo terminal: 20 typed lines echo < 500 ms, snapshots < 100 ms,
    RSS growth < 6 × 16 MB, every flood still running.
  - many_floods.rs::more_floods_than_cores (`#[ignore]`, measurement: cores + 4 floods).
- Red proof: baseline run of the new tests on the unchanged src
  (qa-artifacts/TS3/before.log): `reader_threads_run_below_the_priority_...` FAILED
  "UI nice 10, readers [10, 10, 10, 10]"; green after the change. The other new tests were
  green on the unchanged src once their scripts were right (the selection test first failed
  for a test reason: the echoed CR moved the flood to row 2) — they characterise the reader
  design that already existed and guard it. The `resize` → `term()` change has no test that
  can tell it apart deterministically (lock barging is timing-dependent); measured instead.
- Snapshots changed: none.

## Before / after (same host, load average 4–12 from parallel agents; dev profile, vr-term opt-level 3)
| Measure | before (397f2282 src) | after |
|---|---|---|
| typed line → program has it, during `yes` | 218 µs | 196 µs / 2.6 ms (two runs) |
| `write()` call during flood | 3.5 µs | 4.4–5.8 µs |
| longest snapshot during `yes` | 3.6 ms | 1.4–3.0 ms |
| longest resize during flood (10 000-line scrollback, re-wrap) | 13.8 ms | 17.7 ms |
| 100 MB `yes \| head -c` (flood.rs): throughput / snapshot p99 / max / RSS peak | A/B run 1: 6.5 MB/s, 328 µs, 8.1 ms, 33 MB; run 2: 8.3 MB/s, 373 µs, 2.0 ms, 33 MB | run 1: 8.3 MB/s, 371 µs, 2.9 ms, 33 MB; run 2: 8.7 MB/s, 368 µs, 1.1 ms, 33 MB |
| 6 floods + quiet terminal: echo median / max, longest flooding snapshot, RSS peak | 3.2 / 5.9 ms, 1.0 ms, 43 MB; 3.0 / 7.9 ms, 1.3 ms | 2.6 / 5.3 ms, 0.34 ms; 2.7 / 5.3 ms, 0.46 ms; 43 MB |
| 20 floods (16 cores + 4): echo median / max, longest flooding snapshot, RSS peak | 6.2 / 21.0 ms, 0.96 ms, 128 MB | 4.3 / 13.4 ms, 2.0 ms, 128 MB |
- Reading: the base already met the frame budget (the reader thread, 4 KiB locked slices,
  snapshot priority and coalesced Notify existed); the change shows in the oversubscribed case
  (20 floods: echo max 21 → 13 ms) and removes the one UI call that waited on the bare lock.
  The resize figure is the emulator's re-wrap of 10 000 lines, not lock waiting (same before
  and after). Throughput is not lowered by the reader's nice value (A/B above): the readers and
  the UI share one autogroup, and the flooding program runs in its own session.
- 100 MB of `yes` parses at ~8 MB/s (every 2-byte line scrolls a 120-column grid with history
  rotation): the emulator's speed, outside this task.

## Decisions
- D? (TS3) Backpressure stays the synchronous read → parse design (no queue): the reader reads
  64 KiB only after parsing the previous read, so a program faster than the parser blocks in
  the kernel's PTY buffer; memory is the scrollback-capped grid. Pausing reads for a tab the UI
  has not drawn was rejected: a background `cat`/build would stall until its tab is shown.
- D? (TS3) Reader at nice +10 relative to the thread that started the terminal (capped at 19):
  per-thread on Linux; within the IDE's autogroup it only yields to the UI and other IDE work.

## Commands run + result (trimmed)
```
cargo check --workspace --all-targets (base)          EXIT 0  Finished `dev` profile in 1m 01s
rustfmt --edition 2024 --check <5 changed files>      fmt-ok (after rustfmt on the two new files)
cargo check --workspace --all-targets (after)         CHECK 0
cargo test -p vr-term --lib --test backpressure --test many_floods --test flood --test selection --test pty --test alt_exit
  lib 33 passed; alt_exit 10 passed; backpressure 6 passed; flood 1 passed 1 ignored;
  many_floods 1 passed 1 ignored; pty 22 passed; selection 5 passed
cargo test -p vr-term --test many_floods -- --ignored  1 passed (20 floods line above)
final, on the formatted code:
cargo test -p vr-term --test backpressure --test many_floods --test selection --test leak --test attach
  attach 12 passed; backpressure 6 passed; leak 1 passed; many_floods 1 passed 1 ignored; selection 5 passed
```
Logs: $TEAM_WS/qa-artifacts/TS3/{check-base,before,before-ignored,after,after-ignored,final}.log.
Build output: $TEAM_WS/qa-artifacts/TS3/target (removable). No process left running.

## Out-of-scope issues noticed
- (round 1) the reader-panic case listed here is fixed in this task: see `## Fix round 1`.
- Flood parse speed ~8 MB/s for `yes` (emulator scroll cost).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| process memory figure in tests | capabilities.md, `grep -rn rss_kb crates/vr-term` | moved flood.rs's `rss_kb` into tests/common (one copy) |
| PTY test helpers (spawn, wait_for, has_text, find_row) | capabilities.md "vr-term tests/common" | reused |
| UI-priority emulator access | crates/vr-term/src/terminal.rs `Terminal::term()` | reused for resize |
| thread priority call | rustix `process` feature (already enabled) `getpriority_process` / `setpriority_process` | reused, no new feature or crate |

## Survey: how vr-term reads the PTY today (397f2282)
- Already off the UI thread. Per terminal three helper threads (crates/vr-term/src/terminal.rs):
  reader (own non-blocking dup of the master, `poll` on it + a wake eventfd), writer (input
  queue, capped at `MAX_PENDING_INPUT` = 1 MiB), waiter (`waitid(NOWAIT)` then reap under the
  status lock).
- The reader reads 64 KiB per syscall and parses it synchronously into the emulator in 4 KiB
  slices, taking the emulator lock per slice (`Feed::parse`). There is no queue between
  reading and parsing: when parsing is behind, the reader does not read, the kernel PTY
  buffer fills and the child blocks in `write` (backpressure by construction). Memory is the
  emulator grid (scrollback-capped) + one 64 KiB buffer + the held partial escape sequence.
- The UI never sees output bytes: `Notify` fires on the false→true edge of a `dirty` flag and
  is re-armed by `snapshot()`; the IDE's notify only sets two AtomicBools and the event loop
  (crates/vr-ide/src/event_loop.rs) polls every 16 ms while a shown terminal runs, handles every
  queued key before it draws, and snapshots only the shown terminal per frame (hidden tabs are
  not re-armed, so a busy background tab never wakes the loop). Per-frame work is one snapshot
  = O(screen), independent of output volume.
- UI-side emulator access goes through `Terminal::term()`, which raises `snapshot_waiting`; the
  reader yields before each slice while it is non-zero, so a snapshot waits at most one 4 KiB
  parse.
- Gaps found:
  1. `resize_with_pixels` takes the emulator lock directly (`lock(&self.shared.term)`), not
     through `term()`: during a flood the reader re-takes the (unfair) mutex after every slice,
     so the UI thread's resize can wait behind many slices.
  2. Readers run at the UI thread's CPU priority: N flooding tabs on a box with fewer than N
     free cores compete with the UI thread as equals.
  3. No test covers input latency under a flood, resize during a flood, many floods at once,
     a crashing (SIGSEGV / SIGKILL) child, or the last bytes before a crash.

## Failure cases
- Flood, input within a bound: test crates/vr-term/tests/backpressure.rs::typed_keys_reach_a_flooding_program_within_a_frame_budget
- Flood, memory bounded (100 MB through `yes | head -c`): test crates/vr-term/tests/flood.rs::hundred_megabytes_of_output_keeps_memory_bounded_and_snapshots_responsive (existing, still green)
- Deadlock between reader and UI on the emulator lock (every UI call during a flood): test backpressure.rs::selection_and_scrolling_keep_working_while_output_floods_in, backpressure.rs::resizing_during_a_flood_returns_promptly_and_reaches_the_program
- Lost output at exit (last bytes before the child dies): test backpressure.rs::the_last_bytes_of_a_flood_show_when_the_child_dies_right_after
- Child crash (SIGSEGV, SIGKILL, SIGABRT) shows the exit, never panics: test backpressure.rs::a_child_killed_by_a_signal_shows_its_last_output_and_its_exit
- Resize during a flood: test backpressure.rs::resizing_during_a_flood_returns_promptly_and_reaches_the_program
- Many tabs flooding at once: test crates/vr-term/tests/many_floods.rs::a_quiet_terminal_stays_responsive_beside_many_floods_and_memory_stays_bounded (+ `#[ignore]` more_floods_than_cores for the measurement)
- Readers yield the CPU to the UI thread: test backpressure.rs::reader_threads_run_below_the_priority_of_the_thread_that_started_them
- Selection survives output: test backpressure.rs::selection_and_scrolling_keep_working_while_output_floods_in + crates/vr-term/tests/selection.rs (TS1, rerun)
- Client: background/foreground, network, sign-in, double submit: n-a: a library of PTY threads; no screen state, no network, no account.
- Server/API ownership, auth: n-a: no server code.
- Files: another writer / crash halfway: n-a: no file is written.
- A panic on the reader thread (emulator, alt-screen copy or Notify) ends the tab, never leaves the program blocked, never shows a half-changed emulator (round 1): test backpressure.rs::a_panic_on_the_reader_thread_ends_the_tab_and_never_leaves_the_program_blocked, backpressure.rs::a_panic_on_the_reader_thread_kills_a_program_that_ignores_the_hang_up, src/terminal.rs reader_panic_tests::a_panic_while_the_reader_changes_the_emulator_leaves_an_empty_one_and_no_poisoned_lock

## Self-review
- Lock order unchanged and acyclic: resize takes size → emulator (via `term()`) → alt_left; the
  reader takes emulator → alt_left; snapshot drops the emulator before alt_left; `write` takes
  alt_left alone. `term()` only adds the `snapshot_waiting` counter around the same lock, so no
  new wait can form (the reader spins on that counter only while not holding the lock).
- `lower_own_priority` ignores errors (a sandbox that refuses setpriority leaves the reader at
  the old priority; raising nice never needs privilege). Runs on the reader thread itself,
  so `None` (= calling thread on Linux) is the reader; the UI thread is untouched.
- Attached (remote) terminals share `read_loop`: they get the same priority; attach.rs green.
- Exit paths: last bytes before a kill are drained (EIO only after the buffer is empty);
  the exit raises Notify; every UI call on an ended terminal returns (crash test).
- Tests' wall-clock bounds are loose (250 ms / 500 ms / 100 ms) against measured 0.2–18 ms;
  the oversubscribed case is `#[ignore]` so a loaded shared runner does not flake (BASE-42).
- Nothing in commands/terminal.rs, keymap or settings changed (X6's files).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git -C .worktrees/ts3 status --short`: only crates/vr-term/src/terminal.rs and crates/vr-term/tests/** |
| BASE-2 | pass | public API of vr-term unchanged (no signature in the diff); no call site changed |
| BASE-3 | pass | reader priority test red on base (before.log "UI nice 10, readers [10, 10, 10, 10]"); other new tests characterise existing behaviour, resize change measured — see Red proof |
| BASE-4 | pass | "Commands run + result" above; logs in qa-artifacts/TS3 |
| BASE-5 | pass | every cargo command through run-heavy.sh; nothing left running |
| BASE-9 | pass | round 1: a reader panic is caught (terminal.rs start_io catch_unwind, change_term, end_after_panic); tests backpressure.rs::a_panic_on_the_reader_thread_* and reader_panic_tests green, red on 923fef85 (r1/red.log) |
| BASE-6 | pass | new comments state what the code does (terminal.rs READER_NICE, lower_own_priority, module doc); English |
| BASE-14 | pass | check and test runs as background tasks, read once on completion |
| BASE-16 | pass | `## Reuse` table; capabilities.md lines for vr-term terminal.rs and tests/common updated |
| BASE-19 | pass | notes created before the first change; `## Progress` lines per step |
| BASE-24 | pass | no git add / stash / checkout used; files listed under `## Files` |
| BASE-32 | pass | D-UX4-14 / TS1 selection kept: selection.rs 5 passed, backpressure.rs::selection_and_scrolling_keep_working_while_output_floods_in; D-UX4-3 mouse routing untouched (no input-path change) |
| BASE-38 | pass | rustfmt run only on the two new test files; `rustfmt --check` on the 5 changed files: fmt-ok |
| BASE-42 | pass | runner assumption in the headers of tests/backpressure.rs and tests/many_floods.rs; strict oversubscribed case `#[ignore]` |
| BASE-46 | pass | final.log ran on the formatted final code (backpressure, many_floods, selection, leak, attach) |
| BASE-51 | pass | A/B swap of terminal.rs from copies in qa-artifacts/TS3 (terminal.rs.old/.new), restored and `cmp` printed "restored" |
| BASE-54 | pass | CARGO_TARGET_DIR and logs under $TEAM_WS/qa-artifacts/TS3 only |
| BASE-56 | pass | two small changes (priority call, `term()` in resize); no queue, setting or new type added |
| COST-1 | pass | heavy commands through run-heavy.sh |
| COST-3 | pass | no polling of background output; waited for notifications |
| COST-5 | pass | no process left running (tests' terminals dropped; run-heavy reported none) |
| COST-7 | pass | reads by grep / sed ranges and the Read tool; data checked with /proc reads in tests, no heavier tool |
| COST-8 | pass | edits batched; reads by grep/sed ranges |
| COST-9 | pass | nothing left running at hand-off |
| COST-10 | pass | related set: vr-term lib, alt_exit, attach, backpressure, flood, leak, many_floods, pty, selection |
| COST-16 | pass | trimmed outputs in notes; full logs in qa-artifacts/TS3 |
| COST-26 | pass | only vr-term tests ran; full suite and clippy left to the batch gate (common brief line 13) |
| COST-31 | pass | `## Failure cases` written before code; `## Self-review` above |
| COST-37 | pass | one shared CARGO_TARGET_DIR for check and every test run |
| COST-38 | pass | batch mode: one `cargo check --workspace --all-targets` + related tests as the brief asked |
| COST-39 | pass | run-heavy.sh named no leaked process in any run |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | reader priority and backpressure are fixed in code (READER_NICE, synchronous read→parse); no user-facing choice added |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | `git diff` + new files name none; test scripts use /bin/sh, yes, tempdir only |

n-a: BASE-7 (no commit by the developer) · BASE-8, BASE-17 (no dependency, feature or toolchain change; rustix `process` feature already enabled) · BASE-23, BASE-36, BASE-43 (no input boundary, entry path, app-scope or access change: a library-internal priority and lock path) · BASE-10 (merged into COST-26) · BASE-11, BASE-13, BASE-50 (worked only in .worktrees/ts3 and own notes; nothing deleted) · BASE-12, BASE-28, BASE-29, BASE-30, BASE-31, BASE-40, BASE-41 (no other repository, third-party code, browser, shared app data, container, outward write or credential) · BASE-15, BASE-18 (no task stopped; no sub-agent started) · BASE-20, BASE-22 (nothing removed except a helper moved to common/, grep shows one `fn rss_kb`; no new config/env name) · BASE-21 (no secret in any output) · BASE-25 (guard = fmt + clippy at the batch gate per common brief line 13; fmt --check on changed files passed) · BASE-26, BASE-39, BASE-53 (no rewrite, schema or stored outside value) · BASE-27 (tests write only a tempdir) · BASE-33, BASE-48, BASE-49 (no other system's state relied on; tools used per their docs) · BASE-34 (no step blocked) · BASE-35, BASE-45, BASE-52 (leader rules) · BASE-37 (not a defect fix from a running app) · BASE-44, BASE-55 (no screen or fake adapter flow) · BASE-47 (no computed value shown changed) · COST-2, COST-4, COST-6, COST-11, COST-12, COST-13, COST-14, COST-15, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader / qc / e2e / CI / golden / image / load-run / merge rules; no snapshot or golden in this task; no run over 30 min) · REAL-1, REAL-2, REAL-3, REAL-4, REAL-5, REAL-6, REAL-7, REAL-8, REAL-9, REAL-10, REAL-11, REAL-12, REAL-13 (no screen, copy or visual change: PTY threads and tests only) · USER-5 (no key added or changed) · USER-22 (nothing removed; `rss_kb` moved, `grep -rn "fn rss_kb" crates/vr-term` = 1 hit) · USER-25 (no user doc changed) · design_taste (no UI change)

## Files
crates/vr-term/src/terminal.rs
crates/vr-term/tests/backpressure.rs
crates/vr-term/tests/many_floods.rs
crates/vr-term/tests/common/mod.rs
crates/vr-term/tests/flood.rs

Team files (main tree): .ai-dev-team/workspace/04_dev_TS3.md, .ai-dev-team/capabilities.md (two vr-term lines extended)

DONE TS3

## Fix round 1
Progress:
- copies of terminal.rs and backpressure.rs at 923fef85 in qa-artifacts/TS3/r1 (*.old).
- red run of the new backpressure tests on 923fef85 src: 2 FAILED (status Running), priority test ok.
- fix written; check + `cargo test -p vr-term` + `cargo test -p vr-ide terminal` green; mutants red; restored.

### Fixes
1. [major] fixed — crates/vr-term/src/terminal.rs
   - `start_io` (terminal.rs:511-519): the reader body runs in `catch_unwind`; on unwind it calls
     `end_after_panic`.
   - `change_term` (terminal.rs:218-237): every reader change of the emulator (`Feed::parse`
     terminal.rs:1000-1001, `Feed::leave` terminal.rs:1060-1087) runs under the lock inside
     `catch_unwind`; on a panic the emulator is replaced by an empty one of the same size
     (`Shared::empty_term`, terminal.rs:204-207, same history cap and listener) and the
     alternate-screen copy dropped *before the lock is released*, then the panic resumes to the
     reader's handler. The UI never locks a half-changed emulator and the mutex is not poisoned.
     A panic outside the emulator (Notify, `alt::find_switch`) keeps the intact emulator, so the
     output stays on screen.
   - `end_after_panic` (terminal.rs:1140-1184): re-arms `dirty` and raises Notify (itself
     guarded), sends SIGHUP to the program's group (local pid, or `control.signal` when
     attached), SIGKILL after `KILL_GRACE` if it still runs, and meanwhile reads and drops the
     output so the program never blocks on a full PTY; ends on EOF/EIO, `closed` or the wake fd.
     The waiter then sets `Exited`, so `write` answers `Closed` and the UI shows an ended tab.
   - `signal_group` moved to a free function (terminal.rs:843-873) shared by `Terminal` and the
     reader; `Terminal::signal_group` delegates (terminal.rs:716-718). Same logic and locking.
   - `term_config` (terminal.rs:210-216) shared by `Parts::new` and `empty_term`; `Listener`
     derives `Clone`; `Shared.listener` keeps the template.
2. [minor] fixed — backpressure.rs::reader_threads_run_below_the_priority_of_the_thread_that_started_them
   asserts `nice_of(child pid) == ui` (backpressure.rs:248-251).
3. [minor] fixed — the same test rescans the readers every 10 ms for up to 1 s until all are
   lowered (backpressure.rs:226-246); a thread that ended between listing and reading is skipped
   (`nice_of_opt`, backpressure.rs:311-315).
4. [minor] no code change, decision record: D? (TS3-R1) priority inversion on the emulator lock
   accepted — a nice-10 reader holds the lock for one 4 KiB slice at most, so a UI `term()` beside
   a CPU-bound nice-0 IDE thread waits a few ms at worst; leader may add this line to D-UX4-19.

### Tests (round 1)
- backpressure.rs::a_panic_on_the_reader_thread_ends_the_tab_and_never_leaves_the_program_blocked
  — Notify panics on its first call (on the reader); `exec yes`: `wait_exit` → `Exited`,
  snapshot / resize / write (Err) / scroll / select / selection_text return, group gone.
- backpressure.rs::a_panic_on_the_reader_thread_kills_a_program_that_ignores_the_hang_up —
  `trap '' HUP; exec yes`: `Exited(137)` via the SIGKILL after KILL_GRACE; same calls; group gone.
- src/terminal.rs reader_panic_tests::a_panic_while_the_reader_changes_the_emulator_leaves_an_empty_one_and_no_poisoned_lock
  — `change_term` that writes then panics: panic resumes, mutex not poisoned, emulator empty
  (no `KEPT` / `HALF`), same size, no history, alt-screen copy dropped, capture works.
- reader_threads_run_below_… extended (findings 2 and 3).

### Red proof
- r1/red.log (new backpressure tests on the 923fef85 terminal.rs, before the fix):
  `a_panic_on_the_reader_thread_ends_the_tab_…` FAILED "the tab still runs after its reader
  panicked: Running"; `…_kills_a_program_that_ignores_the_hang_up` FAILED "left: Running right:
  Exited(137)".
- BASE-51 mutants from r1/terminal.rs.new, restored with `cp` and `cmp` ("restored" in both logs):
  - change_term without the replacement → unit test FAILED "left: ('K', 'H') right: (' ', ' ')"
    (r1/mutant.log).
  - child set to nice 15 after spawn → priority test FAILED "the shell's nice value left: 15
    right: 10" (r1/mutant2.log; tests run at nice 10 under run-heavy).
- Finding 3 (flake) has no deterministic red: it is a timing window.

### Commands (round 1, trimmed)
```
cargo check --workspace --all-targets          CHECK 0 (first try: E0283 in the new unit test, Processor type annotated)
cargo test -p vr-term                          lib 34 passed; alt_exit 10; attach 12; backpressure 8; env 1;
                                               flood 1 (+1 ignored); hyperlink 3; leak 1; many_floods 1 (+1 ignored);
                                               place 2; pty 22; selection 5; withheld 1 — all ok
cargo test -p vr-ide terminal                  238 passed, 1 ignored; 2 passed (integration) — EXIT 0
rustfmt --edition 2024 --check terminal.rs backpressure.rs   fmt-ok
```
Logs: $TEAM_WS/qa-artifacts/TS3/r1/{red,check,vr-term,vr-ide,mutant,mutant2}.log. Nothing left running.

### New states (round 1)
- Reader after a panic (draining, then gone). Quit / tab close: `Drop` sets `closed` and fires
  the wake fd → the drain returns, threads join within JOIN_WAIT. Esc/cancel: n-a (no UI state).
  Error halfway (Notify panics again in the recovery): caught, ignored. Second panic: the drain
  touches no emulator. Input changing: `write` answers `Closed` once the waiter marks the exit;
  before that the writer still sends keys to a program being hung up (harmless). Concurrent
  writer: UI calls lock the emulator, which was swapped under that lock. A call that never
  returns: `control.signal` on a dead link blocks only the reader thread; `Drop` detaches it
  after JOIN_WAIT. Tests: the two panic tests (stuck program) and the unit test (corrupt view).

### Self-review (round 1)
- LIFE (races: locks, ordering, shutdown), brief rule list: the emulator is swapped under its own lock before release (change_term), so no UI call sees it half-changed; alt_left taken inside term as before (order term -> alt_left unchanged); the drain ends on `closed`, EOF/EIO or the wake fd, so `Drop` still joins within JOIN_WAIT; signals go through the same status-locked signal_group the UI uses.
- No new lock and no new order: change_term holds `term` and may take `alt_left` (the existing
  order); signal_group keeps its status-lock rule; end_after_panic holds no lock while reading.
- Attached terminals take the same path through `control.signal`; attach.rs 12 passed.
- No public API change; vr-ide terminal tests green.
- `cargo test` prints the expected panic messages of the two tests to stderr (the default hook
  runs before catch_unwind); the IDE's own hook only defers a worker message (recovery.rs).

## Files
crates/vr-term/src/terminal.rs
crates/vr-term/tests/backpressure.rs

Team files (main tree): .ai-dev-team/workspace/04_dev_TS3.md

DONE TS3-R1
