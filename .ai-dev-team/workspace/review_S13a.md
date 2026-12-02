# Review S13a — CHANGES_REQUESTED

Scope: `git -C .claude/worktrees/s13a diff d7ff9cd..f7aa4b0` (one commit f7aa4b0). Code + security, read-only, batch mode. runtime: pending gate (nothing was built or run).

Tools available to me: Read, Bash (read-only), Write (this file only), Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/tests/remote_guard.rs:1454, :1095, :1392, :1684 — mixed sweep cannot see a command that picks the wrong place when path and place agree (SEC-S1)
Scenario: the trap fires only when a path is handed to another place's `PlaceFs`. A command that *chooses* the wrong place hands a consistent `At` to that place's fs, so the trap stays quiet, and the sweep has to catch it. It covers only some directions:
- SSH-active step → LOCAL's own folder `L`: `L` is never snapshotted. `seed_local` (:1095) quietly writes `a.txt`/`src/lib.rs` back before the next window and leaves new files there. `L`'s bytes carry no mark, so the screen check (:1684) never sees them. Local programs started in `L` pass, because mixed mode only checks `names_server_folder` (:1392, :1477). Example: a Placed command that falls back to the LOCAL workspace (`search.*` / `replace` / `file.new` on `app.workspace`) while the SSH place is active shows `local lib a` or writes into `L`, and nothing is reported.
- LOCAL-active step → the first SSH place's own folder (`served(decoy)` on server A): not snapshotted either. `m.seed()` only rewrites its two files, and its bytes (`server a`) carry no mark. Example: with LOCAL active, a command that resolves the place as "first SSH section" creates `Untitled` on server A, and the run stays green.
The second SSH place gets exactly this kind of check (`OTHER_MARK` plus the `pristine_other` snapshot), so the harness already treats "no step shows or writes a place that is neither active nor open in a tab" as an invariant. It is just not applied to `L` or to A.
Fix: (1) Give `L`'s files and server A's copy of the decoy a mark of their own (or the sweep's existing marks). Forbid `L`'s mark on screen and in notices in SSH-active steps, and A's mark in LOCAL-active steps (that step's own tab is of the active place, so it is unaffected). (2) Snapshot `L` (SSH-active steps) and `served(decoy)` (LOCAL-active steps) when the window is made, and report a change instead of reseeding over it. (3) In SSH-active steps, report a local program other than ssh/curl, or LOCAL's background `git` in `L`, as plan line 112 requires ("no local program but ssh and curl").

[major] crates/vr-ide/tests/remote_guard.rs:2884 — the new mixed-window alarms have no self-test (BASE-3)
Scenario: none of the new alarms has a seeded-fault case in "the alarms themselves": a write to a server's copy of `L`, a change of the second place's folder, `SERVER-ONLY`/`OTHER-PLACE` on screen or in a notice, a local program started in or naming the decoy in a mixed window, a LOCAL-active refusal (`not_refused`). Since S13a, `snapshot` returns empty for a missing folder (:222). So a wrong `served_b` / `served` path would make both snapshots empty, and that alarm could never fire with nothing showing it. The notes say "a seeded fault was not run". Only the trap has a red proof.
Fix: add one row per mixed alarm to `remote_guard_alarms_catch_local_writes_spawns_and_children`, or a mixed twin of it, using the existing `act`-on-a-fresh-machine pattern. Each row writes, shows or spawns the fault and asserts the report text. Also make the snapshot of a guarded mixed folder assert the folder exists when the sweep is built.

[minor] crates/vr-ide/src/place_audit_tests.rs:801 — `own-place` can still pass another local call on the same line
Scenario: `scan_in` keeps the first matching pattern. A line like `std::fs::read(at.on(p)?) // place: own-place` is a `std::fs` hit that counts as marked, and the pairing test accepts it because the line has `.on(`. That contradicts the test's doc ("the word cannot pass another local call"). Separately, UFCS `At::on(&at, p)` matches no pattern.
Fix: for `own-place` hits, assert `patterns_of(code) == [".on("]`, and add `"At::on("` to PATTERNS with a scanner sample.

[minor] crates/vr-ide/src/remote_lifecycle_tests.rs:1097 — on the old code the red shows up as a hang
Scenario: on the old `end_places`, `left` is `Some`, and it is dropped on the test thread before `fx.handle.heal()`. If releasing a watch blocks on the cut link, the gate hangs instead of failing. The test also never asserts that `git` was taken.
Fix: assert `ws.watch.is_none()` and `ws.git.is_none()` (or empty) without taking them, then heal.

[minor] scope note (plan line 112) — explorer menu actions, save and AI start are not run in the mixed window; the notes list only the three extra steps as out of scope. Leader decides: S13a or S13b.

Checked and fine: the 7 `own-place` marks (each hands the path back to its own place: `list_on`, `OpFs::back`, git ×4, `spawn_remote`), MARKED counts against grep, `.save()` / `Document::save` hits (file.rs:158 only, guarded by the server-doc return above it and `Backing::External`), fence deletion (no caller left; `fence_allowed` was a no-op since S10a, so no guard is lost), D205 a/b/c, `waits_for_login` shared with `open_queued_logins`, the existing Enter test still in LoginNeeded (`Hold`), the trap's `MISMATCH` reported once, the save-all and spawn layouts, temp dirs only, no real ssh, Tied/TiedApp fakes, `host_b` dropped with the sweep.

## Files read
| File | Status |
|---|---|
| crates/vr-core/src/fence.rs (deleted), lib.rs, place.rs | read |
| crates/vr-ide/src/app.rs, place.rs, place_jobs.rs, places.rs, git.rs | read |
| crates/vr-ide/src/commands/explorer.rs, file.rs, terminal.rs | read |
| crates/vr-ide/src/remote/mod.rs, remote/lifecycle.rs | read |
| crates/vr-ide/src/place_audit_tests.rs, place_tests.rs, remote_lifecycle_tests.rs | read |
| crates/vr-ide/tests/remote_guard.rs | read |
| crates/vr-ide/src/ai_away_auto_tests.rs, ai/team_native_tests.rs | skipped — S15's same diff (brief) |

## Rule check S13a
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff = brief items 1-4 plus plan S13a lines |
| BASE-3 | fail | F2: no red for the mixed alarms; the trap, audit and D205 tests have reds argued in the notes |
| BASE-16 | pass | reuses Host/Sweep/step_in/slash_args, `waits_for_login` shared |
| BASE-22 | pass | the three plan names with the `remote_guard_` prefix |
| COST-39 | pass | tempdirs, in-process servers, Tied/TiedApp, ServerHandles dropped with Host/Sweep |
| USER-4 | pass | no real ssh, nothing outside temp dirs |
| USER-13 | pass | relogin decided by LinkState; the audit pairs marks mechanically |
| USER-20 | pass | cargo check only, through run-heavy |
| SEC-S1 | fail | F1: blind spots toward `L` and toward the active SSH place |
| SEC-S6 | pass | `remote_guard_spawn_cwd_per_place`, 6 layouts; `spawn_remote` sends only its own place's folder |
| SEC-S9 | n-o | runtime pending gate; audit hole F3 (minor) |
| D205 a/b/c | pass | terminal.rs:1735-1741; remote/mod.rs end_places; places.rs SshState doc |

## Re-check (fix round 1, f7aa4b0..7bf40f1) — APPROVED

Read: the whole round diff (remote_guard.rs, place_audit_tests.rs, remote_lifecycle_tests.rs), D210, notes `## Fix round 1`. runtime: pending gate.

| Finding | Status | Evidence |
|---|---|---|
| F1 major (SEC-S1 blind spots) | fixed | `StepGuard` (remote_guard.rs `make_mixed`) snapshots `L` in SSH-active steps and `served(decoy)` in LOCAL-active steps. It is taken after the reseed and before the window is built, and `alarms` reports a change once, then moves the baseline forward. `LIB_MARK` / `FIRST_MARK` are forbidden by active place in `step_in`. With the SSH place active, `ssh_step_may_start` lets through only ssh, curl, `git` in `L` and the plugin git. The save-all and spawn tests act on several places on purpose, so they use the unguarded `mixed_window_any`. |
| F2 major (BASE-3) | fixed | `remote_guard_mixed_alarms_catch_faults` seeds every new alarm and asserts each is quiet for the active place's own folder, programs and mark, and that the final check reports nothing twice. `guarded()` asserts each guarded folder exists, in `Sweep::mixed` and in each StepGuard. A torn spy line now fails closed. |
| F3 minor | fixed | `own_place_wrong` checks every pattern on the line, `At::on(` is a pattern, and the unit test refuses `std::fs::read(at.on(p)?)`. I re-checked the 7 marked lines: each holds only `.on(`, so the MARKED counts are unchanged. |
| F4 minor | fixed | watch and git are read without being taken, then the link is healed, then asserted; `place_bound` is false after `mem::take` (`GitState::default()` has no server). |
| F5 scope (D210) | done | `remote_guard_mixed_window_explorer_actions` (open, expand, new ×3, rename, copy/cut and paste, move, delete, search/replace in folder, hidden/ignored/reveal) and `remote_guard_mixed_window_save_and_ai_start` (save, save as, claude in the active place's folder on the right kind of PTY), with both places active, all guarded. |

The extra exception (git under `<state>/team` in SSH-active steps) is accepted. D160 (`ai::uses_local_state`) runs the prefetch only while the window has a LOCAL AI session. So in an SSH-active step such a line is either a late effect of an earlier LOCAL step's prefetch, or the sign of a LOCAL session started by mistake. In the second case the local `claude` spawn itself is still reported, because `claude` is not exempt. The path is vr-ide's own state and never a server folder. Optional wording fix: the doc of `ssh_step_may_start` says "which the window's LOCAL place starts"; it should say "only while a LOCAL AI session exists (D160)".

Nothing new opened. Left for the gate (the notes say so too): LOCAL delete (trash), the LOCAL `move` prompt and the LOCAL AI start keys have not been run before; if one of them misbehaves, its step fails with an assert, so it cannot pass by mistake.

Rule check update: BASE-3 pass (the mixed alarms' red comes from the self-test); SEC-S1 pass; SEC-S9 n-o (runtime pending gate).
