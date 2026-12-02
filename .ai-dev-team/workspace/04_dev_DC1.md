# DC1 — cleanup engine core (developer notes)

Worktree: .claude/worktrees/dc1, branch team/dc1 (from master ce66408). Target dir: target-dc1. All changes unstaged.

## Progress
- step 0: read plan-cleanup rev 2.1, spec Track C, D125–D129, D137, USER-4/8/13/14. Free disk 49 GB.
- step 1: vr-config `[cleanup]` table (crates/vr-config/src/cleanup.rs), `team.disk_floor_gb`, settings.toml block; `cargo test -p vr-config` green (45+31+8 tests, 6 new in cleanup::tests).
- step 2: engine modules crates/vr-ide/src/cleanup/{mod,probe,procscan,prio,throttle,fsx,lock,log,registry}.rs + tests.rs; App field, one event_loop call, lib.rs mod, libc dep, place_audit LOCAL_STATE row; `cargo test -p vr-ide --lib -- cleanup::` 41 passed (7.3 s). Two first-run failures fixed: slow-mode sleep after a pressure pause pushed batches to 1.1 s (now capped to keep 1 batch/s); procscan was always incomplete on this machine (ssh-agent and systemd --user refuse /proc reads with EACCES) — decision D-DC1-1.
- step 3: full `cargo test -p vr-ide --lib -q` started in background (task bbwp10zen); result: see "Commands" below.
- stopped here on the leader's COST-16 hand-over order (context > 330k). Free disk at last check: 39 GB.
- step 4 (agent 2): read notes, plan rev 2.1, USER-4/8/13/14. Free disk 37 GB. Worktree state matches the hand-over list.
- step 7: fmt fixed by hand from --check (6 new files, layout only); clippy fixed (type alias `fsx::Skip`, `is_multiple_of`, 5 same-type casts, 1 redundant closure); clippy clean.
- step 6: 38 red proofs done (table below); D147 from the leader read — answer in Decisions (D-DC1-1 rev 2).
- step 5: D-DC1-1 revised (rule `procscan::refusal_mark`, see Decisions), 6 procscan tests replace the old one; lib test `a_remote_window_tick_does_nothing` added. `cleanup::` 48 passed in 14.03 s (incl. real-/proc scan complete on this machine with ~400 ssh-agents, systemd --user, gpg-agent).

## HAND-OVER (2)
Agent 2 stopped on the leader's 250k order. No file is in a mutated state: every backup in `.ai-dev-team/workspace/qa-artifacts/DC1/*.orig` was copied back and `cmp` printed nothing (last: event_loop.rs after a diagnostic). All changes unstaged.

### Done by agent 2
- D-DC1-1 rev 2 (procscan `refusal_mark`), 6 new procscan tests + 1 pure test, replacing the old single test. State vs D147: D147's three cases are implemented and tested; one extra exception (kernel-proven refusal: set-id / capabilities / non-dumpable, with a readable cmdline) is kept because D147 as written blocks every target on this machine forever (evidence and reasoning in Decisions). Leader to accept, or to tell the next agent to drop the exception (then `procscan_counts_a_set_id_…` and `procscan_counts_a_process_with_capabilities_…` flip and the real-/proc test `procscan_sees_a_process_whose_cwd_is_under_a_folder` will fail on `complete` on this machine).
- Lib test `a_remote_window_tick_does_nothing`.
- New tests from mutation survivors: `a_folder_swapped_for_another_folder_after_the_scan_is_not_moved`; 0o750 assertion in `the_state_folder_must_be_private_and_real`.
- 38 red proofs (table in "Red proofs").
- fmt by hand (layout only, 6 new files); clippy fixes (`fsx::Skip` alias, `is_multiple_of`, same-type casts, redundant closure); settings.rs apply_table doc comment rewrapped (comment only).
- Deviations and `## Rule compliance` table written (below).

### Gate state
- `cargo fmt --all --check`: clean (run directly after the hand fixes; the settings.rs comment edit came after — rerun).
- `cargo clippy --workspace --all-targets -- -D warnings`: clean (via run-heavy, before the settings.rs comment edit — rerun as part of the guard).
- `cargo test -p vr-config`: 45 + 31 + 8 passed.
- `cleanup::` lib tests: 49 passed (last full `cleanup::tests::` filter runs during the mutation series, all others green).
- Full `cargo test -p vr-ide --lib -q`: 2587 passed, 2 failed, 13 ignored (103 s): `ai_switch_tests::a_late_switch_answer_leaves_a_switch_in_another_phase_alone`, `ai_switch_tests::a_team_tab_switches_with_the_plugin_dir_and_resumes_without_the_first_prompt` (timed out at ai_tests.rs:84). Rerun `ai_switch_tests:: orch::migrate::` → the same 2 + `no_session_id_switches_to_a_new_conversation` failed; `orch::migrate` passed (the watched test is green). Diagnostic: with the `cleanup::tick` call disabled in event_loop.rs (temporary, restored + cmp) the same 2 ai_switch tests still fail (80 passed, 2 failed) → not caused by DC1's tick. Not yet run on master ce66408; the machine was under heavy load from other agents' runs (2 heavy slots always busy).
- NOT RUN yet: `--test remote_guard`; the final guard as one command; the `|| true` / `&& false` grep (the tracked diff checked by eye: none; also grep the untracked `crates/vr-ide/src/cleanup/` and `crates/vr-config/src/cleanup.rs`).

### Left for the next agent
1. Rerun the 3 ai_switch tests on master ce66408 (or ask the leader whether they are a known flake under load); record the answer.
2. `run-heavy.sh cargo test --manifest-path …/dc1/Cargo.toml -p vr-ide --target-dir …/target-dc1 --test remote_guard`.
3. The guard after the last edit: `run-heavy.sh sh -c "cargo fmt --manifest-path …/dc1/Cargo.toml --all --check && cargo clippy --manifest-path …/dc1/Cargo.toml --target-dir …/target-dc1 --workspace --all-targets -- -D warnings"`.
4. `git -C …/dc1 diff -U0 | grep -nE '\|\| true|&& false'` and `grep -rnE '\|\| true|&& false' crates/vr-ide/src/cleanup crates/vr-config/src/cleanup.rs` — both must be empty.
5. Leader decision on D147 vs D-DC1-1 rev 2.

## HAND-OVER (1, first agent)

### Done, file by file
- `crates/vr-config/src/cleanup.rs` (new): `CleanupMode` auto|ask|off, `CLEANUP_CATEGORIES` (14 ids of plan §2), `CleanupSettings` with D128 defaults (auto: team, docker_dangling, docker_build_cache, cargo_targets, npm_cache, pnpm_store; ask: the rest incl. gradle), `code_roots`, ages 7/14/30; `check()` (team never ask, ages 1..=3650, code_roots absolute non-`/` plain, disk_floor_gb 1..=100000). 6 unit tests.
- `crates/vr-config/src/settings.rs`: field `cleanup`, `TeamSettings.disk_floor_gb` (default 20), delegate `crate::cleanup::check(..)?` in `parse`, `[cleanup]` applied key by key like `[remote]`/`[team]` (apply_table doc updated).
- `crates/vr-config/src/lib.rs`: `mod cleanup;` + re-exports (not in the row's file list; needed for a new module).
- `crates/vr-config/defaults/settings.toml`: `disk_floor_gb = 20` in `[team]`, new `[cleanup]` block with comments.
- `crates/vr-ide/Cargo.toml`: `libc = "0.2.191"` (already in Cargo.lock); `Cargo.lock` updated accordingly.
- `crates/vr-ide/src/lib.rs`: `pub mod cleanup;`. `app.rs`: field `cleanup: crate::cleanup::Cleanup` + `Default` init. `event_loop.rs`: one `cleanup::tick(app, now)` call in `background_pass`.
- `crates/vr-ide/src/place_audit_tests.rs`: `"cleanup/"` added to `LOCAL_STATE` with rationale (not in the row's list; the audit fails on any new `std::fs` file otherwise).
- `cleanup/mod.rs`: constants (SCAN_BOX/JANITOR_BOX 60 s, RUN_MAX 30 min, item limits, JANITOR_EVERY 10 min, JANITOR_IDLE 30 s, HEAVY_RECHECK 30 s, HEAVY_AFTER 5 min, battery 30 %), `run_deadline`, `child_wall`, `janitor_gate` (floor overrides load/battery), `Ctx`, `JanitorBody` hook (`no_janitor` stub for DC2), `janitor_pass` (lower thread → gate → ensure 0700 dir → run.lock → log + prune → throttle baseline → `finish_pending` → body), `Cleanup` state, `tick` (remote window / no state dir: returns at once; copies input count; drains reports; registry entry written on a thread only when local roots change and never for a window that never had a root; janitor starts after 30 s without input, not when `cleanup.team = off`).
- `cleanup/probe.rs`: `Clock`/`RealClock`, `Probes`/`SysProbes` (statvfs, loadavg, PSI with load fallback, battery, heavy slots via /proc/locks hex MAJ:MIN without taking a lock), `heavy_lock_paths` (64 slots, same naming as orch/heavy.rs; test compares).
- `cleanup/procscan.rs`: per-uid scan of cwd/root/exe/cmdline/comm/fd (20k cap)/maps on own thread, 2 s deadline; `InUse::uses` (path prefix or path named in an argument at a path boundary), `runs(comm)`; incomplete blocks everything; `unread` and `protected` lists for the log.
- `cleanup/prio.rs`: `command` (shim + pre_exec nice 19 + ioprio idle best effort), `spawn_opts` (no stall, 3 s grace), `lower_current_thread` (tid only), `run` (wait on a thread, TERM at Stop/deadline, KILL after 3 s; never SIGSTOP).
- `cleanup/throttle.rs`: `Throttle` (input 2 s pause polled every 50 ms, relative PSI baseline median of 3 over 2 s, pause > +20, slow > +10 at 100 ms/batch, ≥ 1 batch/s guarantee, unlinks ≤ 512/100 ms, `last_input_at`, `Flow` for the "throttled: system busy" line), `Pace` trait, `Unpaced`.
- `cleanup/fsx.rs`: `walk` (openat+getdents, NOFOLLOW, same dev, fd-stack iterative, budget, skip callback, partial), `state_dir_ok`/`ensure_state_dir`, `Expect`, `aside` (re-stat + compare dev/ino/uid, fresh random name checked free, trash.list append+fsync BEFORE rename, RENAME_NOREPLACE with documented fallback), `drain` (non-recursive, NOFOLLOW, u+rwx own dirs only, other dev/uid stops, Stop-aware), trash.list (hex paths, separate trash.lock, atomic rewrite), `finish_pending` (only `.vr-ide-trash-*` names whose dev/ino match; mismatches dropped without deleting).
- `cleanup/lock.rs` (run.lock flock NB + owner file, 0600, NOFOLLOW), `cleanup/log.rs` (log-YYYYMMDD.txt 0600, escaped lines, prune keeps 14, `quote_argv`), `cleanup/registry.rs` (`open/<pid>` hex roots, atomic, dead pids removed, `pid_alive`).
- `cleanup/tests.rs`: 41 tests (fake clock, fake probes recording thread ids); AC-C4 proofs: nice 19 of shim/child/grandchild from /proc stat field 19, worker tid nice 19 and caller untouched, TERM at deadline + KILL reaped ≤ 3.8 s, pause leaves child in S/R state and only Stop ends it, input stops walk progress within 1 s and resumes after 2 s, no new item until 2 s idle, PSI io 35 vs baseline 5 pauses at 1 batch/s, slow mode, steady-high PSI 200k batches within box, scan walk ends at 60 s fake box, janitor pass ends at 60 s fake box, real 200k-file tree with 2 s box returns ≤ 2.3 s; plus fsx/trash/lock/log/registry/gate/tick tests (tick: no probe call on the UI thread).

### Left from the row
1. Full lib run: 1 failure in orch::migrate (see Commands); rerun it alone and on master. Risk to check: existing tests that set `app.ai.state_dir` and run `background_pass` now get a `<state>/cleanup/open/<pid>` registry entry (and, with `now` ≥ 30 s later, a janitor pass) in their temp state dir.
2. `cargo test -p vr-config` again (after nothing changed there since step 1 — still needed per gate), `--test remote_guard`.
3. Red proofs: NONE done yet. Plan of mutations (one per behaviour, cp to scratchpad `/tmp/claude-1000/-home-rainy-DEV-vr-ide/0aecf216-8f84-47af-b695-15eda5ba90da/scratchpad/red/` first, Edit, run filtered test, cp back, cmp): team=ask check; settings.toml default; `[cleanup]` per-key apply (remove `|| key == "cleanup"`); prio NICE→10 in pre_exec; `lower_current_thread` Some(tid)→None; JANITOR_BOX in `janitor_pass` ×2; `prio::run` deadline condition removed; inject SIGSTOP in `prio::run` loop (pause test must see state T → red); INPUT_QUIET→0; PAUSE_ABOVE→200; drop `held < MIN_BATCH_EVERY`; absolute PSI in `rise`; aside drop dev/ino compare; drain statat without NOFOLLOW; finish_pending skip dev/ino check; aside skip trash_append; walk `>=`→`>` budget; flock Shared; log prune keep+1; registry no remove; tick calls a probe on the UI thread; JANITOR_IDLE compare; gate `f < floor`→`>`; HEAVY_RECHECK→JANITOR_EVERY; procscan PermissionDenied → note; `names` boundary `|_| true`; /proc/locks radix 10; heavy path `.N`→`-N`; battery min→max; state_dir_ok mask 0o007; baseline median index 0; walk batch check `% (BATCH*1000)`.
4. DONE-gate guard after the last edit: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` (not run yet; expect possible `unnecessary_cast` on `st_ino as u64` / `st.st_mode as _` — fix by hand from output), then `git diff -U0 | grep -nE '\|\| true|&& false'` (untracked new files must be checked too, e.g. grep the cleanup/ dir directly).
5. Per-ID `## Rule compliance` table in this file (USER-4, USER-8, USER-13, USER-14, D125, D127–D129, D137, SEC-C1..C8, M1–M10/m6/m10/m12, AC-C4, BASE/COST). Quote USER-n texts from .ai-dev-team/user-rules.md.
6. i18n: DC1 adds no user-facing UI text (log lines are English file content; settings comments in settings.toml). Decided: no en/vi keys in DC1 (D137 n-a); DC2/DC6 add theirs.

### Decisions (user away; recorded here for decisions.md)
- D-DC1-1 rev 2 (agent 2; vs leader D147): implemented rule, `procscan::read_process` + `refusal_mark`:
  1. a process whose /proc/<pid> belongs to another uid is not read and does not count (= D147);
  2. any /proc error other than EACCES (and other than ENOENT/ESRCH = process gone), the 20k fd cap or the 2 s deadline → scan incomplete → every candidate blocked (= D147);
  3. a same-uid process with an EACCES entry (cwd/root/exe/fd/maps) → incomplete → every candidate blocked (= D147), EXCEPT when the kernel's own reason is visible and its command line is readable: `/proc/<pid>/status` (always readable) shows mixed Uid or Gid fields (set-id exec), non-zero CapPrm/CapEff, or the entry owners of fd/maps are another uid (non-dumpable). Such a process counts with what stays readable (its cmdline always, plus any readable link) and is logged in `protected` as `<pid> <comm> (<mark>)`.
  Why D147 as written cannot work: on this machine every candidate would be blocked forever. Evidence (stat/status, 2026-12-01): ~400 `ssh-agent` of uid 1000 (Gid 1000 1000 115 1000 = setgid; cwd/exe/fd/maps owned by 0 → EACCES), `systemd --user` (all ids 1000, CapPrm/CapEff 0x800000000 → EACCES on cwd/fd though owned 1000), `gpg-agent` (all ids 1000, no caps, made itself non-dumpable → fd owned 0). All are same real uid with unreadable cwd/fd, so D147 makes `complete = false` on every scan and the janitor (USER-14) never removes anything. The exception keeps D147's safety reason: a refusal is accepted only where the kernel proves the cause, and a build/editor/tool that holds files in a target (cargo, rustc, node, git, sh) never execs set-id, holds capabilities or turns itself non-dumpable; an unexplained refusal still blocks. The exe-outside-target idea of the brief could not be used: exe is the first entry the kernel hides. Residual risk (recorded): a program built in a target and chmod g+s to a supplementary group, run from inside that target with an unreadable cmdline-free path — accepted as negligible; its cmdline argv[0] still names the target when started by path.
  Tests: `procscan_does_not_read_processes_of_another_uid`, `procscan_refusal_without_a_kernel_mark_keeps_the_scan_incomplete`, `procscan_odd_read_error_makes_the_scan_incomplete`, `procscan_past_the_fd_cap_is_incomplete`, `procscan_set_id_process_with_an_unreadable_command_line_keeps_the_scan_incomplete`, `procscan_counts_a_set_id_process_the_kernel_hides_by_what_stays_readable`, `procscan_counts_a_process_with_capabilities_the_kernel_hides`, `refusal_mark_reads_set_id_capabilities_and_foreign_entry_owners`, and the real-/proc `procscan_sees_a_process_whose_cwd_is_under_a_folder` (complete on this machine).
- D-DC1-1 (first agent, superseded by rev 2): an EACCES on a /proc entry of a process of our uid (kernel hides non-dumpable or capability-holding processes: ssh-agent, systemd --user, setuid/setgid programs) does not make the scan incomplete; the process counts as using no path (its cmdline/comm are still read) and is listed in `InUse::protected` for the log. Any other read error, the fd cap or the 2 s deadline keeps "incomplete → block every path item". Without this the janitor could never remove anything on this machine.
- D-DC1-2 remote windows: `cleanup::tick` returns first (no thread, file, process); a window that never had a local root writes no registry entry (keeps remote_guard's Home-layout overlap check clean after a disconnect, which leaves an empty workspace).
- D-DC1-3 heavy slot probe: lock paths built from env (AI_DEV_TEAM_LOCK / TMPDIR) for slots 1..=64 instead of `HeavyConfig::resolve` (which may spawn `nproc`/git); missing file = free; heavy.rs unchanged; a test pins equality with `HeavyConfig::resolve(..).slot_lock(n)`.
- D-DC1-4 busy→free trigger: no extra watcher thread; while a heavy slot was busy within the last 5 min, a held/locked pass re-looks every 30 s, otherwise every 10 min.
- D-DC1-5 janitor input gate is checked on the UI side (30 s since last input, the window start counts as input); load/battery/free checked in the worker before any write.
- D-DC1-6 `disk_floor_gb` lives in `[team]` (plan §3) → second field in settings.rs besides `cleanup`; `gradle` accepts auto|ask|off with default ask (DC4/DC6 show it info-only).
- D-DC1-7 a pass's throttle starts with the UI-seen last input time (`last_input_at`), so a pass right after a key press still waits 2 s.
- D-DC1-8 `JanitorBody` is a fn-pointer hook with stub `no_janitor`; DC2 sets `Cleanup::default().janitor_body = janitor::run` (one line in mod.rs).

### Red proofs / restore state
Backups in `.ai-dev-team/workspace/qa-artifacts/DC1/*.orig`; after each run `cp` back + `cmp` (empty = identical). Each row: mutation → test(s) red.
| # | file | mutation | red |
|---|---|---|---|
| C1 | vr-config/cleanup.rs | team=ask check made dead | `a_bad_key_warns_and_only_that_key_keeps_its_default` |
| C2 | defaults/settings.toml | npm_cache auto→ask | `defaults_follow_the_d128_table` |
| C3 | vr-config/settings.rs | `[cleanup]` dropped from key-by-key apply | `a_bad_key_warns_…` ("bad cleanup") |
| P1 | prio.rs | pre_exec nice 19→10 | `every_child_and_grandchild_runs_at_nice_19` (10 vs 19) |
| P2 | prio.rs | worker thread nice 19→0 | `the_worker_thread_lowers_only_itself`. (Some(tid)→None is an equivalent mutant on Linux: who=0 is the calling thread.) |
| P3 | prio.rs | deadline removed from `run` | `a_child_past_the_deadline_…` (Exited(124) after 60 s) |
| P4 | prio.rs | SIGSTOP to the child group each poll | `a_pause_never_stops_a_running_child` ("child state T"); no stopped process left (ps -C sleep,sh) |
| T1 | throttle.rs | INPUT_QUIET 2 s→0 | 4 tests (pause, no-new-item, stop-paused, input-stops-walk) |
| T2 | throttle.rs | PAUSE_ABOVE 20→200 | `io_pressure_35_over_a_baseline_of_5_…` |
| T3 | throttle.rs | pause without the 1-batch/s guarantee | `io_pressure_35_…` (Stop vs Go) |
| T4 | throttle.rs | absolute PSI (baseline ignored) | `a_200k_scan_at_high_but_steady_pressure_…`, `pressure_10_points_up_…` |
| T5 | throttle.rs | median index len/2→len/9 | `the_baseline_is_the_median_of_three_…` |
| T6 | throttle.rs | unlink cap ×100 | `unlinks_are_capped_at_512_per_100_ms` |
| F1 | fsx.rs | aside compares uid only (no dev/ino) | first run: SURVIVED (only link swap was tested) → added `a_folder_swapped_for_another_folder_after_the_scan_is_not_moved` → red |
| F2 | fsx.rs | drain statat follows links | `aside_then_drain_…never_follows_a_link`, `a_crash_after_the_rename_…` |
| F3 | fsx.rs | finish_pending dev&&ino → dev\|\|ino | `an_entry_whose_dev_ino_no_longer_match_…` |
| F4 | fsx.rs | no trash.list append before rename | 3 tests (crash-after-rename, aside+drain, stopped-drain) |
| F5 | fsx.rs | walk budget `>=`→`>` | `walk_counts_…honours_budget_and_skip` |
| F6 | fsx.rs | state_dir mask 0o077→0o007 | first run: SURVIVED (test used 0o755) → test now also checks 0o750 → red |
| F7 | fsx.rs | walk batch check every 256k | 3 tests (60 s box, input stops walk, real 200k 2 s box) |
| L1 | lock.rs | exclusive → shared flock | `one_pass_holds_the_run_lock_at_a_time` |
| G1 | log.rs | prune keeps 15 | `the_log_is_private_escaped_and_keeps_14_days` |
| R1 | registry.rs | dead pids kept | `the_registry_lists_live_windows_roots_and_drops_dead_ones` |
| B1 | probe.rs | /proc/locks major parsed decimal | `proc_locks_device_is_hex_…`, `a_held_flock_shows_in_proc_locks_…` |
| B2 | probe.rs | slot path `.N`→`-N` | `heavy_lock_paths_match_the_heavy_runner` |
| B3 | probe.rs | battery min→max | `battery_is_the_lowest_and_discharging_when_any_is` |
| M1 | mod.rs | gate floor `<`→`>` | `the_janitor_gate_…`, `a_busy_heavy_slot_…` |
| M2 | mod.rs | HEAVY_RECHECK→JANITOR_EVERY | `a_busy_heavy_slot_brings_the_next_look_to_30_s` |
| M3 | mod.rs | remote early return made dead | `a_remote_window_tick_does_nothing` ("no janitor pass") |
| M4 | mod.rs | tick reads load1 on the UI thread | `tick_does_no_probe_or_file_work_on_the_ui_thread` |
| M5 | mod.rs | janitor idle 30 s→10 s | `input_within_30_s_defers_the_janitor_…` |
| M6 | mod.rs | JANITOR_BOX ×2 in `janitor_pass` | `a_janitor_pass_ends_at_its_60_s_box_on_fake_time` (120 s) |
| S1 | procscan.rs | argument boundary any byte | `procscan_matches_paths_named_in_arguments_at_a_path_boundary` |
| S2 | procscan.rs | every refusal explained (D147 broken) | `procscan_refusal_without_a_kernel_mark_…`, `refusal_mark_reads_…` |
| S3 | procscan.rs | other uids read | `procscan_does_not_read_processes_of_another_uid` |
| S4 | procscan.rs | unreadable cmdline still explained | `procscan_set_id_process_with_an_unreadable_command_line_…` |
All 38 files restored; every `cmp` printed nothing. Two survivors (F1, F6) closed with new assertions; one equivalent mutant (P2 variant) noted.

### Commands run
- `run-heavy.sh cargo test --manifest-path …/dc1/Cargo.toml -p vr-config --target-dir …/target-dc1 -q` → ok (45 / 31 / 8 / 0 passed).
- `… -p vr-config --lib cleanup` → 6 passed.
- `… -p vr-ide --lib --no-run` → first E0502 borrow error in fsx::drain (fixed), then built.
- `… -p vr-ide --lib -- cleanup::` → first 38/40 (2 failures, fixed as above), last 41 passed in 7.26 s.
- `… -p vr-ide --lib -q` (background task bbwp10zen) → exit 101: `2580 passed; 1 failed; 13 ignored` in 108.85 s. The one failure is `orch::migrate::tests::migrate_waits_while_a_run_is_active` (migrate_tests.rs:274, `assertion failed: matches!(r.run(false), Outcome::Committed(_))`). Not investigated (hand-over order). orch/migrate does not call cleanup code, so a timing flake under load is likely, but this is not proven. Next step: rerun that test alone, then on master ce66408 if it fails again.
- Nothing else left running (no servers, watchers or browsers started; the test children are reaped by their tests).

### Deviations from the row's file list (decided, user away)
- `crates/vr-config/src/lib.rs` (+4 lines): `mod cleanup;` and the re-exports. The row adds the new module `vr-config/src/cleanup.rs`; a Rust module is unreachable without a `mod` line in its crate root, and vr-ide needs `vr_config::CleanupMode` etc. No behaviour change.
- `Cargo.lock` (+1 line, `"libc"` in vr-ide's dependency list): the row adds `libc` to `vr-ide/Cargo.toml`; cargo records it in the lock. libc 0.2.191 was already locked by other crates, so no new package or version.
- `crates/vr-ide/src/place_audit_tests.rs` (+5 lines): `"cleanup/"` in `LOCAL_STATE` with its reason. The audit fails on every new module that touches `std::fs` unless it is listed; the cleanup engine only touches its own `<state>/cleanup` folder, /proc and /sys, and `tick` returns first in a remote window (proved by `a_remote_window_tick_does_nothing` and `--test remote_guard`).
- `crates/vr-config/src/settings.rs` also carries `TeamSettings.disk_floor_gb` (plan §3 puts it in `[team]`), see D-DC1-6.

## Rule compliance
| ID | Rule (quoted for USER-n) | Status | Evidence |
|---|---|---|---|
| USER-4 | "vr-ide stays self-contained — never change other applications or system settings (terminal emulator shortcuts, gsettings, shell rc files, desktop config) to make a vr-ide feature work; vr-ide adapts instead" | pass | DC1 writes only `<state>/cleanup/` (0700, owner-checked) and test tempdirs; priority is set only on its own thread and children (`prio.rs`); no system setting, rc file or other app touched. Exception 3 scope (system categories) is DC3–DC6, not here. |
| USER-8 | "the team (ai-tool / vr-team) checks for and cleans leftover build output by itself so the disk never fills … Only the team's own build output and worktrees are removed, never user data or caches outside the project." | pass (engine) | DC1 is the engine: `janitor_pass` gate + run.lock + trash.list; the removal rules themselves are DC2. Removal path is aside → drain with dev/ino/uid re-check (F1–F4 red proofs), never follows links. |
| USER-13 | "vr-ide code is the primary decision maker: every decision code can make deterministically … is made by vr-ide code, not left to the model or to the user" | pass | Janitor start, idle gate, load/battery/floor gate, recheck interval, pause/slow decisions, process-in-use decisions are all code (`tick`, `janitor_gate`, `Throttle`, `procscan`); no model or prompt involved. |
| USER-14 | "disk cleanup is done by vr-ide code itself while the IDE runs — a watcher, not the AI leader or agents … removes only the team's own build output … when no process uses them; never user data or caches outside the project. Heavy commands still refuse to start when free space is too low." | pass (engine) | `cleanup::tick` in `event_loop::background_pass`; janitor every 10 min / 30 s after a heavy slot frees; floor overrides load/battery; `procscan` "no process uses them" with D-DC1-1 rev 2 (unexplained refusal blocks). Heavy-command refusal is existing heavy.rs, unchanged. |
| D125 | target dirs kept until merged; never read the user's real account/credential/state stores | pass | Tests use tempdir state folders only; I never read or listed ~/.local/state/vr-ide/accounts, ~/.claude, ~/.ssh (one attempt to grep a tool-result file under the accounts dir was refused by the classifier and not retried); target-dc1 kept. |
| D147/D148 | another uid not counted; same-uid unreadable cwd/root/fd → incomplete; other /proc error blocks; D148: kernel-marked refusal (set-id, caps, non-dumpable) with readable cmdline is accepted | pass (with D148) | The leader's D148 (decisions.md, 01/12 08:35) accepts the exception implemented as D-DC1-1 rev 2. Each case has a test; S2/S3/S4 red proofs. |
| AC-C4 | "CPU and IO priority of every child is nice 19 / idle class (read from /proc); a pass never exceeds its time box; foreground latency …" | pass (DC1 part) | nice 19 child/grandchild/shim and worker tid from /proc stat field 19 (P1, P2 red); scan 60 s / janitor 60 s fake-time boxes, real 200k tree 2 s box ≤ 2.3 s, TERM+KILL reaped ≤ 3.8 s (P3, M6, F7 red); pause never stops a child (P4 red). ionice best effort, not asserted (M2). Latency test is DC7. |
| D127–D129 | scope, defaults, janitor-only unattended | pass | `defaults_follow_the_d128_table` (C2 red); only the janitor hook runs unattended (`JanitorBody`, stub until DC2). |
| D137 | i18n en/vi | n-a | DC1 adds no UI text (log lines are file content). |
| SEC-C4 | symlinks/TOCTOU | pass | NOFOLLOW everywhere, dev/ino/uid compare before NOREPLACE rename (F1 survivor closed by a new test), drain never follows links (F2). |
| SEC-C5 | concurrent instances | pass | run.lock exclusive flock (L1), registry dead pids dropped (R1), trash.list recovery (F3, F4). |
| SEC-C8 | children | pass | no SIGSTOP (P4), deadline TERM/KILL (P3), procscan 2 s deadline. |
| m10 | /proc/locks hex | pass | B1 red. |
| LocalOnly (remote) | remote window does nothing | pass | `a_remote_window_tick_does_nothing` (M3 red) + `--test remote_guard`. |
| BASE-10 / COST | related tests, heavy wrapper, nothing left running | pass | every cargo command via run-heavy.sh; no server/watcher/browser started; mutated children reaped (ps -C sleep,sh clean). |

## Finish
Run by agent 3 on the dc1 tip (unstaged). Free disk 38 GB at start, 34 GB at the end (floor 25 GB).
- `run-heavy.sh cargo test -p vr-ide --target-dir target-dc1 --test remote_guard` → 15 passed, 0 failed (227.8 s; moved to background after 180 s, exit 0).
- Guard `run-heavy.sh sh -c "cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings"`: first run FAILED fmt: one layout diff in `crates/vr-ide/src/cleanup/fsx.rs` (`state_dir_ok`, a condition split over 3 lines that fits on one). Fixed by hand (layout only). Rerun → fmt clean, clippy clean (Finished, no warnings).
- `git diff -U0 | grep -nE '\|\| true|&& false'` → empty. `grep -rnE '\|\| true|&& false' crates/vr-ide/src/cleanup crates/vr-config/src/cleanup.rs` → empty.
- ai_switch tests alone on the dc1 tip (`--lib -- --exact ai_switch_tests::<name>`): `a_late_switch_answer_leaves_a_switch_in_another_phase_alone` 3/3 ok (0.19-0.29 s); `a_team_tab_switches_with_the_plugin_dir_and_resumes_without_the_first_prompt` 3/3 ok (0.19-0.21 s); `no_session_id_switches_to_a_new_conversation` 3/3 ok (0.48-0.69 s).
- Same three on master 653099d (detached worktree `.claude/worktrees/dc1-master`, `CARGO_TARGET_DIR` = target-dc1): 3 passed, 0 failed. Worktree removed with `git worktree remove --force`; dc1 `git status` unchanged (9 modified, `cleanup.rs` and `cleanup/` untracked).
- Conclusion: the three tests pass alone on both tips; the earlier timeouts (ai_tests.rs:84) appear only in the full parallel run under machine load, and DC1's tick was not the cause (earlier diagnostic with the tick disabled still failed). Master was NOT run under the same full-suite load, so "known flake under load" is not proven by a master failure; the evidence is pass-alone 3/3 here.
- Nothing left running (no server, watcher, browser or background task of mine).

### Open questions
- Row file list vs reality: vr-config/src/lib.rs, Cargo.lock and place_audit_tests.rs had to change too — leader to accept or move.
- D-DC1-1 (EACCES = protected process) changes the plan's "unreadable process → incomplete" rule; leader/reviewer to confirm.
- Remote-window proof is by code (`is_remote()` early return) + remote_guard run; there is no lib unit test that builds a remote App for `cleanup::tick`.

## Fix round 1

### Progress
- r1 step 0: read review_DC1.md, notes, D147-D149. Free disk 26 GB (floor 25).
- r1 step 1: read procscan/mod/registry/throttle/fsx and the tests; unshare -rm fails (uid_map EPERM: no unprivileged user namespaces) -> finding 3 uses a test seam for the mount id.
- r1 step 2: procscan fixes (D149 plain_start, fd/readdir errors noted, uses through links) + 4 tests written; next mod.rs/registry/throttle.
- r1 step 3: registry OpenRoots{complete}+holds, write retry (REGISTRY_RETRY 5 s), Hold::HeavyBusy + Ctx.recheck + full_due, shared input stamp (throttle::INPUT_STAMP) written; next fsx (3, 4, 6, 9).
- r1 step 4: fsx fixes (mount id via statx + seam, aside post-rename check + move back / r1 restore entry, drain opens by expected inode, O_PATH route for 0o000/0o300), place_audit lists DC1 files one by one; all new tests written. Building.
- r1 step 5: build hit a stale vr-config fingerprint in target-dc1 (the master run of agent 3 shared the target dir) -> touched vr-config sources (mtime only), rebuilt. D149 alone left the real scan incomplete on (sd-pam) (non-dumpable, argv "(sd-pam)", parent systemd --user) -> D-DC1-9 helper rule + test. cleanup:: 65 passed in 8.27 s.
- r1 step 6: 16 red proofs done (table in Fix round 1), every backup copied back and cmp empty.
- r1 step 8: notes written (fixes, decisions, red proofs, rule table).
- r1 step 7: fmt fixed by hand (layout), clippy fixes (2 same-type casts, is_multiple_of); real-/proc test made robust: REAL_PROC mutex (the D149 test child is a non-dumpable process of ours) + up to 5 scans (a dying process seen once: "sleep (non-dumpable): no command line"). cleanup:: 65 passed twice; vr-config 45/31/8; remote_guard + full lib run next, then the guard again.

### Fixes (review_DC1.md, 5 major + 6 minor), files changed
crates/vr-ide/src/cleanup/{procscan,mod,registry,throttle,fsx,tests}.rs, crates/vr-ide/src/place_audit_tests.rs. All unstaged.

| # | Fix | Test(s) |
|---|---|---|
| 1 | `procscan::plain_start` (D149): a kernel-marked process counts only when argv[0] is absolute or a bare name that vr-ide's PATH resolves under /usr, /bin, /sbin, /lib*, never under $HOME (lexical and canonical), and no non-option argument is relative; its program path is added to `paths`, so a program under a candidate marks it used. Otherwise the scan is incomplete (reason logged without the command line). `scan_in` takes an `Origin` (PATH dirs, HOME). | real: `a_non_dumpable_server_started_with_a_relative_argument_in_a_target_keeps_the_scan_incomplete` (python3 `server.py` from a temp target, `prctl(PR_SET_DUMPABLE,0)`, a one-entry /proc linked to the real one); unit: `plain_start_needs_an_absolute_or_system_program_and_no_relative_argument` (`./x`, `target-qc/debug/vr-server`, `node server.js`, $HOME program, home-first PATH) |
| 2 | `Hold::HeavyBusy`; `Ctx.recheck` is set for a short recheck before the next full pass is due (`Cleanup.full_due` = 10 min after the last pass that ran). A recheck that finds the slot busy returns after the probe (no lock, log, finish_pending or body) unless below the floor; the first look finding it free runs in full. | `a_recheck_that_finds_the_heavy_slot_busy_runs_no_full_pass` (3 busy rechecks: held HeavyBusy, body count 1, no new log line; free → full pass, next look 10 min) |
| 3 | `fsx::mount_id` (statx STATX_MNT_ID; no mount id → error, fail closed). walk: every opened child folder with another mount id is not entered, sum partial. drain: every opened folder (root included) must have the parent's mount id, else `Failed("another mount inside")`. **Seam, not a real bind mount**: `unshare -rm` fails here (uid_map EPERM, no unprivileged user namespaces), so `fsx::seam::fake_mount(ino, id)` (cfg(test), thread-local) fakes the mount id. | `walk_does_not_enter_a_bind_mount_of_the_same_file_system`, `drain_stops_at_a_bind_mount_and_removes_nothing_beyond_it` |
| 4 | `aside` re-stats the renamed name (dev/ino/uid/dir). Mismatch → rename back with NOREPLACE (name checked free first), drop the list entry, error "moved back". If the rename back fails → a marked `r1` trash entry (dev/ino of what was moved, the name to move back to) replaces the drain entry, error "listed to move back"; `finish_pending` moves such entries back (`Pending::Restored`), never drains them. Test hooks `seam::Step::{AsideChecked, AsideRenamed}`. | `a_folder_swapped_between_the_check_and_the_rename_is_moved_back`, `a_swapped_folder_that_cannot_go_back_at_once_is_moved_back_by_the_next_pass` |
| 5 | Registry: `registry_job` returns success; `registry_roots` is set only on success; a failure retries after `REGISTRY_RETRY` (5 s) until it succeeds. `open_roots` returns `OpenRoots { roots, complete }`: NotFound = empty and complete; any other read_dir / entry / read error, a damaged line, or an entry with more than 256 roots (new `*` line) = incomplete. `OpenRoots::holds(path)` is the callers' check: true when incomplete (every project item blocked) or in/around a root. `Ctx::open_roots` returns it. | `a_registry_that_cannot_be_read_in_full_holds_every_project_item`, `a_registry_entry_that_failed_to_write_is_written_again` (a file where `open/` goes, removed, written on the retry) |
| 6 | drain opens the root (and every child) expecting the inode it stat'ed; `open_own` compares `st_ino` of the opened fd. Hook `Step::DrainRootChecked`. | `drain_checks_the_inode_of_the_folder_it_opens` |
| 7 | `/proc` listing entry errors and fd-dir entry / fd-link read errors (other than gone) go to `note`/`failed` (EACCES → kernel-mark rule; other → incomplete). | `procscan_an_fd_link_that_cannot_be_read_makes_the_scan_incomplete` |
| 8 | `uses(dir)` compares `dir` as given and canonicalized; argument paths (absolute, or after `=`) are resolved through links (longest existing ancestor) into `InUse::arg_paths`. | `uses_matches_a_folder_named_through_a_link_on_either_side` |
| 9 | EACCES on opening an own folder → `open_unreadable`: O_PATH+NOFOLLOW open, check dev/ino/uid, chmod 0700 through `/proc/self/fd/N` (lands on that inode), reopen through the same link. | `drain_opens_own_folders_without_read_permission` (0o000 and 0o300) |
| 10 | place_audit: `"cleanup/"` replaced by the 9 DC1 files one by one. | audit green; removing `cleanup/procscan.rs` turns `place_audit_every_audited_line_is_marked` red |
| 11 | Shared stamp `<state>/cleanup/input.stamp` (0600, NOFOLLOW): `tick` marks input and has a thread rewrite it at most once per second (only a window with a local root, D-DC1-2); `Throttle::shared_input` treats a changed mtime (looked at every 50 ms) as input, and a stamp younger than 2 s at pass start as input now. `Ctx::throttle` wires it. | `input_writes_the_shared_stamp_off_the_ui_thread_at_most_once_a_second`, `typing_in_another_window_pauses_the_pass` |

### Decisions (user away)
- D-DC1-9 (narrows D149 for one case; leader to confirm): with D149 alone the real scan stayed incomplete on this machine because of `(sd-pam)` (non-dumpable, command line is the one word `(sd-pam)`, parent `/usr/lib/systemd/systemd --user`), present on every systemd login, so USER-14 could never remove anything. Rule `procscan::plain_helper`: a kernel-marked process whose command line is a single `(word)` title (alnum and `-_.@:`) counts only when its `PPid` process is ours and the parent's own command line passes `plain_start`. Test `a_systemd_helper_counts_only_under_a_plain_parent` (parent `./x` → incomplete; title with a space → incomplete).
- D-DC1-10: D149's "the scan for that target is incomplete" is applied as "the scan is incomplete" (every target blocked): the process's cwd is hidden, so which target its relative path names cannot be known. Stricter, simpler.
- D-DC1-11: the registry retry waits 5 s between attempts (no thread per frame on a full disk).
- D-DC1-12: the input stamp is written only by windows with a local root (keeps D-DC1-2: a window that never had a local root writes nothing); a full pass is still due every 10 min even while a slot stays busy (`full_due`), so a slot that never frees cannot hold the janitor off for good.
- Test robustness: the real whole-machine scan test and the D149 test share a `REAL_PROC` mutex (the D149 child is a non-dumpable process of ours); the whole-machine test scans up to 5 times 250 ms apart, because a process caught while exiting (seen once: `sleep (non-dumpable): no command line`) correctly makes one scan incomplete.
- Build note: target-dc1 held a stale vr-config fingerprint from agent 3's master run with the same target dir (first build failed with "no field cleanup"); touching the 3 vr-config sources (mtime only) fixed it.

### Red proofs (round 1)
Backups `.ai-dev-team/workspace/qa-artifacts/DC1/r1-*.orig`; each: cp, one Edit, filtered run, cp back, `cmp` empty.
| # | file | mutation | red |
|---|---|---|---|
| R1 | procscan.rs | relative-argument check made dead | real D149 test (`!seen.complete` fails: the old D148 result), `plain_start_…` |
| R7 | procscan.rs | fd read_link error ignored | `procscan_an_fd_link_that_cannot_be_read_…` |
| R8a | procscan.rs | canonical form of `dir` not used | `uses_matches_…` (dir through a link) |
| R8b | procscan.rs | `arg_paths` not filled | `uses_matches_…` (argument through a link) |
| R9d | procscan.rs | `plain_helper` ignores the parent | `a_systemd_helper_counts_only_under_a_plain_parent` |
| R2 | mod.rs | recheck only before the first full pass (`full_due.is_none()`) | `a_recheck_that_finds_the_heavy_slot_busy_runs_no_full_pass` (held None at the 30 s recheck) |
| R5a | mod.rs | failed write sets `registry_roots` (old behaviour) | `a_registry_entry_that_failed_to_write_is_written_again` |
| R11b | mod.rs | input does not mark the stamp due | `input_writes_the_shared_stamp_…` |
| R5b | registry.rs | unreadable/damaged entry keeps `complete` | `a_registry_that_cannot_be_read_in_full_…` |
| R11a | throttle.rs | stamp change never counts | `typing_in_another_window_pauses_the_pass` |
| R3a | fsx.rs | walk mount check made dead | `walk_does_not_enter_a_bind_mount_…` |
| R3b | fsx.rs | drain mount check made dead | `drain_stops_at_a_bind_mount_…` |
| R4 | fsx.rs | return Ok right after the rename (no post-check) | both swap-back tests (a first attempt with `\|\|` in a let chain did not compile; restored, cmp empty) |
| R6 | fsx.rs | opened-fd inode check made dead | `drain_checks_the_inode_of_the_folder_it_opens` |
| R9 | fsx.rs | EACCES route disabled | `drain_opens_own_folders_without_read_permission` |
| R10 | place_audit_tests.rs | `cleanup/procscan.rs` removed from the list | `place_audit_every_audited_line_is_marked` |

### Rule compliance (round 1)
| ID | Rule (quoted for USER-n) | Status | Evidence |
|---|---|---|---|
| USER-4 | "vr-ide stays self-contained — never change other applications or system settings … vr-ide adapts instead" | pass | new writes only `<state>/cleanup/input.stamp` and `open/<pid>` (0600, NOFOLLOW, 0700 folder); chmod only on own folders inside an aside folder; no system setting touched |
| USER-8 | "… Only the team's own build output and worktrees are removed, never user data or caches outside the project." | pass | finding 3 (no crossing into a bind mount, R3a/R3b red), finding 4 (a swapped-in folder is moved back, never drained, R4 red), finding 6 (R6 red) |
| USER-13 | "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | pass | D149/D-DC1-9 rule, recheck/full pass, registry retry and fail-closed, cross-window pause: all code |
| USER-14 | "disk cleanup is done by vr-ide code itself while the IDE runs … removes only the team's own build output … when no process uses them" | pass | D149 (R1 red) with a real non-dumpable relative-start process; the real whole-machine scan is complete on this machine (ssh-agent, gpg-agent, systemd --user, (sd-pam)), so the janitor can still work |
| D149 | marked process counts only with absolute/system argv[0], not under $HOME/candidate, no relative argument | pass (+ D-DC1-9, D-DC1-10 for the leader) | `plain_start`, tests above |
| D147 | other /proc errors block | pass | finding 7 (R7 red) |
| D125 | never read account/credential stores | pass | only tempdirs, /proc of own processes (status, one cmdline of systemd --user and the sd-pam status to explain the failure); no account store, ~/.claude or ~/.ssh read; command lines are not logged |
| SEC-C1 | process scan blocks used targets | pass | findings 1, 7, 8 |
| SEC-C4 | links / TOCTOU / mounts | pass | findings 3, 4, 6, 9 (O_PATH + /proc/self/fd chmod, inode-checked) |
| SEC-C5 | concurrent instances / open roots | pass | finding 5 (fail closed, retry) |
| SEC-C8 | children | pass (unchanged) | no new child handling |
| BASE-10 / COST | heavy via run-heavy.sh, related tests only | pass | all cargo runs via run-heavy.sh; test child processes killed and reaped |
- r1 step 9: remote_guard 15 passed (215 s). Full lib run 1: 2603 passed, 2 failed (a_held_flock_…, one_pass_holds_the_run_lock_… : lock still held right after drop; a child forked by another parallel test holds a copy of the fd until its exec) -> both now wait up to 2 s (`eventually`). Full lib run 2 started.
- r1 step 10: full lib run 2: 2605 passed, 0 failed, 13 ignored (108.9 s). Guard after the last edit (a layout-only line in tests.rs): fmt clean, clippy clean (Finished, no warnings). `git diff -U0 | grep -nE "\|\| true|&& false"` empty; same grep over crates/vr-ide/src/cleanup empty. Free disk 32 GB. Nothing left running.

## Round 2 minors

Scope: review_DC1.md round 2, m1-m5, test-first. Worktree .claude/worktrees/dc1 (team/dc1, head 6b36e04), target-dc1.

- r2 step 1: red tests written in crates/vr-ide/src/cleanup/tests.rs (m1 plain_start option values, m2 parent must be systemd --user, m3 new drain test with mode 000 + fake_mount, m4 holds through links, m5 mtime-only stamp + new Off test).
- r2 step 2: red run (cleanup::): 60 passed, 7 failed. The 6 new/changed tests failed at their new asserts (tests.rs:615 m1, :680 m2, :1544 m3, :1795 m4, :2081 and :2102 m5). The 7th, a_child_past_the_deadline_gets_term_then_kill_and_is_reaped_within_3_s (tests.rs:834), touches no changed code; it is rechecked after green.
- r2 step 3: fixes in procscan.rs (m1 option `=` value, m2 parent exactly `<systemd> --user` with <systemd> in /usr/lib/systemd/systemd, /lib/systemd/systemd, /usr/bin/systemd, and plain_start), fsx.rs (m3 open_unreadable checks dev, ino, then mount id on the O_PATH fd before the chmod), registry.rs (m4 holds compares both sides as given and canonicalized, via new `forms`), throttle.rs (m5 open without truncate + File::set_times(mtime), no data written), mod.rs (m5 no stamp and stamp_due cleared while cleanup.team = off). Green: cleanup:: 67 passed, 0 failed (the 7th red of step 2 passed too).
- r2 step 4: red proof. procscan.rs: the systemd/--user check removed -> a_systemd_helper_counts_only_under_a_plain_parent FAILED (tests.rs:680). fsx.rs: the mount check in open_unreadable removed -> drain_refuses_an_unreadable_folder_on_another_mount_with_its_mode_untouched FAILED (left 448 = 0o700, right 0). Backups qa-artifacts/DC1/r2-procscan.rs.orig, r2-fsx.rs.orig; both copied back, cmp empty.
- r2 step 5: fmt --check: 5 layout diffs in my new test lines, applied by hand (no cargo fmt write); recheck clean. clippy --workspace --all-targets -D warnings: Finished, no warnings. Full lib run started (background).
- r2 step 6: full lib run: 2607 passed, 0 failed, 13 ignored (117.5 s); no flake to judge. `git diff -U0 | grep -nE "\|\| true|&& false"` empty. Nothing left running (the background test run exited 0). Changes unstaged.

### Rule compliance (round 2)
| ID | Status | Evidence |
|---|---|---|
| D149 / D-DC1-9 | pass | m1 option values, m2 systemd-only parent (red proof) |
| SEC-C4 / USER-8 | pass | m3 mount checked before chmod (red proof: mode 0o700 vs 0) |
| SEC-C5 | pass | m4 holds through links |
| USER-4 / M9 | pass | m5 mtime-only stamp, none while cleanup.team = off |
| D125 | pass | only tempdirs and the worktree read |
| BASE-10 / COST | pass | cargo via run-heavy.sh; one full lib run |

## QC adoption and merge check

Head 467a4fb (master already merged by the leader). Logs: qa-artifacts/DC1/merge/.

- Adopted QC's 3 tests into crates/vr-ide/src/cleanup/tests.rs without `#[ignore]` and the `qc_dc1_` prefix (helper renamed `listed_entry`), all assertions kept; rustfmt wrapping only.
- fsx::aside now refuses an item whose owner uid is not euid before any trash entry or rename ("... is not owned by this user"). Test `aside_refuses_an_item_owned_by_another_uid_before_any_rename` uses a new `#[cfg(test)]` seam `fsx::seam::fake_owner(ino, uid)` (chown needs root); expect.uid = euid+1 equal to the faked owner.
- Red proof: qa-artifacts/DC1/r3-fsx.rs.orig (before), r3-fsx.rs.green (after). With the check disabled the test fails ("changed while it was moved aside; moved back", merge/red.log); green copied back, cmp clean.
- fmt --check clean (after hand-fixing 3 spots), clippy --workspace --all-targets -D warnings clean, vr-config 45+31+8 pass, remote_guard/hook_roots/no_vr_team pass, diff grep for `|| true` / `&& false` empty (working tree and master...HEAD), changed.txt saved.
- `-p vr-ide --lib`: 2662 passed, 1 failed (lib.log): `remote_ai_tests::qc_s8a::remote_ai_qc_s8a_places_flow`. Not a flake: failed 2/2 alone (flake1.log, flake2.log): "unexpected state subfolders in the SSH window: {"cleanup"}". The test runs `background_pass` 5 times while a local window holds an SSH session; `cleanup::tick` (app.is_remote() is false there) touches `<state>/cleanup`, which the spy whitelist (`team`, `ai-away`, `.tmp*`) rejects. Caused by DC1; remote_ai_tests.rs was not in the diff.

### Round 2 (D153)
- remote_ai_tests.rs: `cleanup` added to the allowed state subfolders of the S8a spy, with a comment (the window is local, its janitor serves local roots only). The test has no hook that attributes a spy line to the janitor (server paths are on this machine and the fake claude touches them too), so no server-path assert was added. DC2 must keep the janitor to local roots.
- S8a alone 3/3 pass (merge/s8a-1..3.log).
- Full lib run 2 (merge/lib2.log, host load average 14, 518 s): 2658 pass, 5 fail, all load timeouts. Alone: stall_tick, shift_pageup pass in the five-alone run; both ai_switch tests pass alone (sw-1.log, sw-2.log); none are in the diff.
- cleanup::tests::procscan_sees_a_process_whose_cwd_is_under_a_folder failed alone under load ("no answer within 2s": the product's 2 s whole-/proc deadline). The test now passes its own 30 s deadline to `procscan::scan` instead of `procscan::DEADLINE` (the deadline is not its subject); passes after (proc-2.log). Product code unchanged.
- fmt --check and clippy -D warnings clean (fmt2.log, clippy2.log).
- Not re-run: one more full `--lib` after the last edits (only tests.rs procscan test and remote_ai_tests.rs whitelist changed; both run alone green).
- Final gate on head d463416 (merge/final-*.log): lib 2662 pass, 1 fail (remote_lifecycle_disconnect_ends_terminals_helper_and_master_and_goes_local, load flake, not in the DC1 diff), passes 3/3 alone; remote_guard, hook_roots, no_vr_team pass; clippy -D warnings clean.
