# S13a mixed-window sweep, place audit, S10b leftovers
Mode: implement · side fe+core (vr-ide, vr-core) · worktree .claude/worktrees/s13a (team/s13a from team/ssh-ws d7ff9cd) · build mode batch (COST-38, USER-20: one compile check, no tests)

## Progress
- read: plan row S13a, notes carried, §4/§5; D184, D205, D176; 04_dev_S10b, review_S10b, 04_dev_S12, review_S12
- [code] vr-core fence.rs deleted (`pub mod fence` gone); At::on doc names the vr-ide `own-place` exceptions
- note: a dry-run `git rm -n` probe was denied by the guard (BASE-24); not retried; the file was removed with plain `rm` as the guard says
- [code] vr-ide place.rs `fence_allowed` gone, place_tests fence case gone; `fenced` markers → `guarded` (app.rs, place_jobs.rs, places.rs, explorer.rs ×2); `own-place` marks on the 7 `At::on` calls (explorer ×2, git ×4, terminal ×1); file.rs `.save()` marked
- [code] place_audit_tests: PATTERNS + `.save()`, `Document::save`, `.on(`; MARKERS `fenced` → `own-place`; MARKED rows; new pairing test; scanner samples
- [code] D205: terminal.rs Enter on ended login tab reopens only when `remote::waits_for_login`; remote/mod.rs `end_places` drops watch+git on the bounded worker after shutdown; places.rs SshState docs; 2 lifecycle tests
- [code] remote_guard.rs mixed window: MixedRoots (LOCAL `~/proj/lib`, `SERVER-ONLY` copies on both servers, second server `eve@otherbox` with `OTHER-PLACE` bytes), attach_all (trap armed), Sweep::mixed / mixed_window / with_other, mixed alarms and screen marks, slash_args refactor, sweep_commands_mixed, sweep_slash_mixed, spawn_case; 4 new tests
- [notes] &Path Document API call sites listed for S13b
- [check] first check: 4 base errors in ai_away_auto_tests.rs and ai/team_native_tests.rs (the leader's note: S15 fixed them) -> S15's diff applied with git apply -> second check green, no warnings
- leader note (S15 renames `end_place_later` in remote/mod.rs and touches remote/lifecycle.rs): my edits there stay minimal (end_places body + doc, `waits_for_login` added, one call in open_queued_logins) and call the current names

unverified: no test run (batch mode, USER-20). The tree compiles (Check result).

## Files changed (repo-relative, worktree .claude/worktrees/s13a)
| File | Change |
|---|---|
| crates/vr-core/src/fence.rs | deleted (the retired fence shim; plain rm) |
| crates/vr-core/src/lib.rs | `pub mod fence` and its comment gone |
| crates/vr-core/src/place.rs | `At::on` doc: only a place's own fs; in vr-ide each call is an `own-place` exception counted by the audit |
| crates/vr-ide/src/place.rs | `fence_allowed()` gone; module doc names the harness's mismatch trap |
| crates/vr-ide/src/place_tests.rs | `place_no_window_arms_the_process_fence` gone (nothing left to arm) |
| crates/vr-ide/src/place_audit_tests.rs | PATTERNS + `.save()`, `Document::save`, `.on(` (`.on()` with no argument is not a hit); MARKERS `fenced` -> `own-place`; MARKED rows updated; new `place_audit_at_on_lines_and_own_place_marks_match`; scanner samples |
| crates/vr-ide/src/app.rs, place_jobs.rs, places.rs, commands/explorer.rs | `fenced` markers -> `guarded` with the reason |
| crates/vr-ide/src/commands/explorer.rs, git.rs, commands/terminal.rs | `// place: own-place (...)` above the 7 `At::on` calls (explorer `list_on`, `OpFs::back`, git x4, terminal `spawn_remote`) |
| crates/vr-ide/src/commands/file.rs | `// place: guarded` above `doc.save()` in `save_doc` |
| crates/vr-ide/src/commands/terminal.rs | Enter on an ended login tab: closes it; reopens the login only when `remote::waits_for_login` (D205 a) |
| crates/vr-ide/src/remote/mod.rs | `waits_for_login` (link state LoginNeeded); `end_places` takes each place's watch and git and drops them on the bounded worker after `shutdown` (D205 b) |
| crates/vr-ide/src/remote/lifecycle.rs | `open_queued_logins` uses `waits_for_login` (same check, one place) |
| crates/vr-ide/src/places.rs | `SshState` docs: `Live` covers given-up links; `Disconnected` is a restored or already taken out place (D205 c) |
| crates/vr-ide/src/remote_lifecycle_tests.rs | 2 tests (D205 a, b) |
| crates/vr-ide/tests/remote_guard.rs | mixed-window harness, stale "Until S10b" comment rewritten (`leave_place` doc), fence wording -> mismatch trap, 4 tests, 3 long doc lines rewrapped |
| crates/vr-ide/src/ai_away_auto_tests.rs, ai/team_native_tests.rs | base compile errors fixed with S15's own diff (8f422bd), per the leader's note |

## Tests for the gate (each with the red it shows on the old code)
Gate: `cargo test -p vr-ide --test remote_guard -- --test-threads=1` and `cargo test -p vr-ide --lib -- place_audit remote_lifecycle terminal`.

| Test | Red on the old code |
|---|---|
| remote_guard::remote_guard_mixed_window_sweep | new coverage (no harness for a window with LOCAL + 2 SSH places before). It turns red on any command that, with the first SSH place or LOCAL active, writes the decoy or a server's copy of LOCAL's folder, touches the second SSH place's folder, starts a local program naming the SSH folder, shows another place's mark, misses its SSH refusal or is refused on LOCAL. No product fault is known; a seeded fault was not run (batch mode) |
| remote_guard::remote_guard_save_all_with_focus_on_other_place | red if Save all routes by focus (`active_place`) instead of each tab's place: a server buffer would go to LOCAL's disk (decoy alarm) or the wrong server (file content assert). Three focus layouts: explorer cursor on B with A's tab active; cursor on LOCAL with B's tab active; A's server tab focused with LOCAL's tab active |
| remote_guard::remote_guard_spawn_cwd_per_place | red if a new terminal starts outside the folder of the place it acts on (6 layouts: places.last, explorer cursor, active tab; A, B, LOCAL); a local shell in the decoy or a server shell in another server's root is caught by the "another place's folder" assert |
| remote_guard::remote_guard_mismatch_trap_reports_a_path_handed_to_another_place | red before S13a: `attach_all` did not arm `PlaceFs::set_mismatch_trap`, so the foreign `At` was refused silently and nothing was reported |
| place_audit_tests::place_audit_at_on_lines_and_own_place_marks_match | red on the old tree: the 7 `At::on` lines carried no `own-place` mark (and `.on(` was no pattern) |
| place_audit_tests (existing scan + MARKED counts) | red on the old tree: `.save()` in file.rs unmarked, `fenced` marks no longer a marker word |
| remote_lifecycle_tests::enter_on_an_ended_login_tab_of_a_place_not_waiting_only_closes_it | red: the old Enter always called `reopen_login`, so a relogin opened on a Connected link |
| remote_lifecycle_tests::window_close_on_a_hung_link_lets_go_of_watches_and_git_off_the_ui_thread | red: the old `end_places` left `ws.watch` set (asserted None after shutdown) |

## &Path `Document` API still in use (input for S13b)
Typed twins exist (`Document::open_local`, `save_as_local`, `save_as_seen_local`, `DiskVersion::of_local`); these call the `&Path` forms or the `doc.path`-based methods.

Production, vr-ide:
- crates/vr-ide/src/app.rs:2042 `doc.check_disk()` in `App::recheck`
- crates/vr-ide/src/app.rs:2081 `doc.reload()` in `App::after_disk_check`
- crates/vr-ide/src/app_workspace.rs:991 and :1014 `DiskVersion::of_path(path)`, :1007 `doc.save_as_seen(path, seen)` in `save_workspace`
- crates/vr-ide/src/workspace.rs:251 `DiskVersion::of_path(file)` in `Workspace::from_file`
- crates/vr-ide/src/commands/file.rs:158 `doc.save()` in `save_doc` (marked `guarded`; server docs return earlier)
- crates/vr-ide/src/commands/file.rs:480 `DiskVersion::of_path(path)` in `take_version`
- crates/vr-ide/src/commands/file.rs:596 `doc.save_as_seen(target, seen)` and :598 `doc.save_as(target)` in `save_as_doc`
- crates/vr-ide/src/commands/file.rs:800 `doc.save_overwrite_seen(seen)` in `keep_mine`
- crates/vr-ide/src/commands/file.rs:849 `doc.reload()` in `reload_doc`

Production, other crates (the intended owners):
- crates/vr-fs/src/place.rs:215 `Document::open`, :220-223 `save` / `save_overwrite_seen` / `save_as` / `save_as_seen`, :228 `DiskVersion::of_path`, :232 `reload`, :236 `check_disk` (LocalFs)
- vr-core internals: document.rs, watch.rs, safe_replace.rs

Display-only path (`Document::from_bytes`, `Backing::External`, never read or written): crates/vr-ide/src/place_jobs.rs:807, :1357; crates/vr-ide/src/commands/file.rs:109; crates/vr-remote/src/fs.rs:1061, :1121.

Tests (`&Path` forms on temp files):
- crates/vr-ide/src/workspace_tests.rs:399, :408 `DiskVersion::of_path`
- crates/vr-ide/src/explorer_tests.rs:1608, place_tests.rs:218, search_tests.rs:1491, remote_search_tests.rs:386, remote_file_tests.rs:1409 `Document::open`
- crates/vr-ide/src/remote_file_tests.rs:1390 `DiskVersion::of_path`
- crates/vr-ide/src/ai/changes_tests.rs:851, :1900, :1977 `Document::open`, :876 `save_overwrite()`
- crates/vr-ide/src/recovery.rs:471, :473 and commands/search.rs:2777 `Document::open` (cfg(test) modules)
- crates/vr-fs/src/place.rs:677 `DiskVersion::of_path` (cfg(test)); crates/vr-core/tests/place.rs, crates/vr-fs/tests/place.rs, vr-core watch.rs tests

## Check result
```
first:  error[E0433]: cannot find `RemotePlace` in `place` --> crates/vr-ide/src/ai_away_auto_tests.rs:195:35
        error[E0433]: cannot find type `Arc` in this scope --> crates/vr-ide/src/ai/team_native_tests.rs:920:22
        error[E0425]: ... `ServerFs` in module `crate::place_tests` --> crates/vr-ide/src/ai_away_auto_tests.rs:194:49
        error[E0599]: no method named `become_remote` ... --> crates/vr-ide/src/ai_away_auto_tests.rs:195:7
        (fixed with S15's diff of those two files)
second: ( cd .claude/worktrees/s13a && CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/S13a/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets --keep-going )
        Checking vr-ide v0.1.0 (.../worktrees/s13a/crates/vr-ide)
        Finished `dev` profile [unoptimized] target(s) in 16.45s   (exit 0, no warnings)
```

## Reuse
| Need | Reused | Note |
|---|---|---|
| second server | `testkit::remote_at` through `Host::serving_at` | root beneath the first's prefix so its programs count as the helper's |
| per-step alarms | `Sweep::step_in`, `alarms`, `wait_left`, `keep_left` | mixed mode adds only the LOCAL-folder and other-place checks |
| command / slash lists | `registry::all_commands`, `SLASH_COMMANDS`, `slash_args` (extracted from `sweep_slash`) | one arg list for both sweeps |
| place refusal text | `place::not_available` via `refusal` | `not_refused` for LOCAL |
| lifecycle fixtures | `world`, `sleeping_login`, `connect_place`, window fixture, `handle.cut()` | D205 tests |
| login state check | `remote::waits_for_login` (new) | shared by terminal Enter and `open_queued_logins` |
| base compile fix | S15's diff (8f422bd) | same text, so the merge has no conflict |

## Deviations
- Plan B2 also names `DiskVersion::of_path` as an audit pattern; not added here: its 4 production call sites (app_workspace.rs:991, :1014, workspace.rs:251, file.rs:480) are exactly what S13b moves to `DiskVersion::of_local`, so S13b adds the pattern with that move (listed below).
- New marker word `own-place` (replaces `fenced`): a reviewed `At::on` call that hands a path back to the same place; the audit pairs every `.on(` line with it both ways.
- Two compile checks instead of one: the first stopped on base errors in two test files outside this row; the leader's note said to apply S15's fix.
- The guard sweep covers the first SSH place and LOCAL active (plan §6 wording); the second SSH place active is covered by the save-all and spawn tests (its own bytes are expected on screen there, so the full sweep guards it as the "other place").

## Out of scope (for later rows)
- docs/remote.md:230 still describes the "Place fence" of the old one-place window (docs row, S14).
- Extra plan steps `ssh_base_with_server_doc_active`, `open_result_after_focus_change`, `paste_across_places_refused` are not in the S13a brief.
- S13b: move the vr-ide `&Path` call sites above to `LocalPath` / `PlaceFs`.

## Self-review
- Audit: `.on(` matches only with an argument; `own-place` count per file is exact in MARKED and the pairing test checks marker == call both ways, so a new `At::on` without a mark, or a stale mark, is red.
- Trap: armed once per process in `attach_all`; the hook records only messages starting `place mismatch:`; `step_in` does not double-report the trap's panic; `Machine::new` fails on violations left unread.
- Mixed alarms: local programs are allowed in a mixed window (LOCAL is a real local place) unless they start in or name the decoy; servers' L copies and B's folder are snapshot-checked; marks checked on screen and in notices.
- save-all: answers the quit dialog's Save all directly (`answer_quit(app, 0)`), the code path of the button; B's file reset before each window.
- spawn: expected cwd compared after canonicalize; any new spy line or child in another place's folder or the decoy fails.
- end_places: watch and git dropped after `shutdown(true)` on the same bounded worker, so a hung watch backend cannot block the UI past CLOSE_WAIT.
- Comments English, no bug history; lines kept within 100 columns by hand (the only longer line is a pre-existing string literal).

## Commands run
- grep/sed/perl/git diff/git apply on the worktree (reads, edits, S15 patch)
- 2 x `run-heavy.sh cargo check --workspace --all-targets` (output in Check result)

Nothing left running: both checks finished; no server, watcher or test process started.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to the brief's items 1-4 plus the plan's S13a lines (fence shim, trap, marker, save patterns); the 2 base compile fixes copy S15's, per the leader's note |
| BASE-2 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-3 | n-a | red/green run waits for the batch gate (USER-20); the red of each new test on the old code is listed in Tests for the gate; fix round 1 adds seeded-fault rows for every mixed alarm (remote_guard_mixed_alarms_catch_faults) |
| BASE-4 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-5 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-6 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-7 | n-a | no commit by this agent (leader commits) |
| BASE-8 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-9 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-10 | n-a | related tests not run (batch mode, USER-20); gate command listed |
| BASE-11 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-12 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-13 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-14 | pass | checks ran in the foreground within the limit; no sleep or until loop |
| BASE-15 | pass | nothing killed; only my own checks, finished |
| BASE-16 | pass | Reuse table: guard harness (Machine, Host, Sweep, step_in, alarms), testkit::remote_at, lifecycle fixtures, S15's fix |
| BASE-17 | pass | nothing installed or upgraded |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress lines in this file |
| BASE-20 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-21 | pass | no secret in code, logs or notes |
| BASE-22 | pass | the three required names kept with the file's `remote_guard_` prefix (`cargo test mixed_window_sweep` matches) |
| BASE-23 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-24 | pass | nothing staged |
| BASE-25 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-26 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-27 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-28 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-29 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-30 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-31 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-32 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-33 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-34 | pass | the dry-run removal probe through git was denied (BASE-24): not retried, noted in Progress; the file was removed with plain rm as the guard message says |
| BASE-35 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-36 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-37 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-38 | pass | rustfmt style kept by hand (fmt not allowed in batch mode) |
| BASE-39 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-40 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-41 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-42 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-43 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-44 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-45 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-46 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-47 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-48 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-49 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-50 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-51 | n-a | no mutation run (batch mode) |
| BASE-52 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-53 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-54 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-55 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-1 | pass | both checks went through run-heavy.sh |
| COST-2 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-3 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-4 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-5 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-6 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-7 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-8 | pass | a `python3 -` heredoc edit was blocked by the guard; all edits then with Edit, perl -pi and git apply |
| COST-9 | pass | nothing left running |
| COST-10 | pass | gate list limited to the related tests |
| COST-11 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-12 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-13 | pass | check logs and the S15 patch only in the scratchpad; target in qa-artifacts/S13a/ |
| COST-14 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-15 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-16 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-17 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-18 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-19 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-20 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-21 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-22 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-23 | pass | one progress line per step group |
| COST-24 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-25 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-26 | pass | no tests run; compile checks only: the first stopped on 4 base errors in two test files (fixed as S15 did), one more check proved the tree green; nothing else; fix round 1: exactly one check |
| COST-27 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-28 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-29 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-30 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-31 | pass | Self-review section |
| COST-32 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-33 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-34 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-35 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-36 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-37 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-38 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-39 | pass | every fake server is a Host whose ServerHandle drops with its test; sweeps wait for their threads (Sweep::finish); bounded waits (ANSWER); the hung-watch lifecycle test heals its handle |
| USER-1 "Keybindings follow VS Code's default Linux keybindings for e" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-2 "vr-ide is a terminal editor — every mockup or preview show" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-3 "no mockup/design-option round for vr-ide UI work — the lea" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-4 "vr-ide stays self-contained — never change other applicati" | pass | no real ssh; in-process servers and spies live in temp dirs; installed vr-ide, its state and ~/.claude untouched |
| USER-5 "vr-ide has its OWN hotkey set, one key per command, no alter" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-6 "when the user approves a proposal ('làm theo đề xuất'," | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-7 "when a Claude/Codex session in vr-ide hits a usage limit (5-" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-8 "the team (ai-tool / vr-team) checks for and cleans leftover " | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-9 "once the user says 'treo máy' (away), the run stays in away" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-10 "every status message to the user carries one overall ETA for" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-11 "while away (USER-9) no step of the leader or of any agent ma" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-12 "while away (USER-9) the leader asks nothing and proposes not" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-13 "vr-ide code is the primary decision maker. Every decision th" | pass | code decides: login reopened only when the link state is LoginNeeded, watch and git dropped by end_places itself, the audit pairs `.on(` with `own-place` mechanically |
| USER-14 "disk cleanup is done by vr-ide code itself while the IDE run" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-15 "every status message to the user carries the current ETA tab" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-16 "every row whose dependencies are met starts at once, in para" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-17 "while the machine is left running, a rejected or denied tool" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-18 "anything to remember for this project (rules, preferences, E" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-19 "while the machine is left running (away), vr-ide itself must" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-20 "Rust builds never run in parallel and never per task. Develo" | pass | cargo check only, queued through run-heavy.sh, own target dir; no test, build, clippy or fmt; never parallel |

## Fix round 1 (review_S13a.md, D210; base f7aa4b0)
unverified: no test run (batch mode, USER-20). The tree compiles (check below).

### Progress
- [fix1] read review_S13a.md (2 major, 2 minor, scope note) and the leader's D210 brief
- [fix1 code] remote_guard.rs: per-step guard (StepGuard) for the folder of the place that is not active, LIB/FIRST marks, SSH-active program rule, torn spy line fails closed, guarded folders must exist; mixed explorer, save and AI start tests; mixed alarm self-test
- [fix1 code] place_audit_tests.rs: `At::on(` pattern, `own_place_wrong` (every pattern on an own-place line), its unit test
- [fix1 code] remote_lifecycle_tests.rs: watch and git read, never taken, before heal; git bound first
- [fix1 check] one cargo check through run-heavy.sh: green, no warnings

### Files changed (repo-relative)
| File | Change |
|---|---|
| crates/vr-ide/tests/remote_guard.rs | F1, F2, F5 (below) |
| crates/vr-ide/src/place_audit_tests.rs | F3 |
| crates/vr-ide/src/remote_lifecycle_tests.rs | F4 |

### Per finding
- F1 [major], SEC-S1:
  - New marks. `LIB_MARK` ("LOCAL-LIB") is in the bytes of LOCAL's files (`LOCAL_FILES`). `FIRST_MARK` ("FIRST-PLACE") is in the bytes of the first server's copy of the SSH folder (`FIRST_FILES`, written by `seed_first` after `Machine::seed`).
  - `Sweep::mixed_window(active)` sets a `StepGuard` before the window is built:
    - SSH active: it snapshots LOCAL's folder `L`.
    - LOCAL active: it snapshots `served(decoy)` on server A.
  - `alarms` reports each change as "LOCAL's folder (SSH place active) …" or "the first SSH place's folder (LOCAL active) …". It reports a change once, then takes the new state as current. The next window's reseed runs only after the leftovers check has reported.
  - `step_in` forbids marks by active place: `LIB_MARK` on screen or in a notice with the SSH place active, `FIRST_MARK` with LOCAL active. The step's own tab belongs to the active place, so it is unaffected.
  - With the SSH place active (`ssh_step_may_start`), a local program or child is reported unless it is one of: ssh, curl, git in `L`, or vr-ide's own plugin download (git in `<state>/team`, which the window's LOCAL place starts).
  - A spy line without a folder (torn) is now reported in mixed mode too: "left no folder", fail closed.
  - The save-all and spawn tests act on several places on purpose. They use `mixed_window_any()`, which has no StepGuard and checks each place itself.
- F2 [major], BASE-3:
  - `guarded(dir)` asserts that the folder exists before taking its snapshot. `Sweep::mixed` calls it for `L`, `served(decoy)`, both servers' copies of `L` and the second place's folder. Each mixed step's StepGuard also uses it.
  - New `remote_guard_mixed_alarms_catch_faults`, built on `alarm_mixed` (one guarded step on a fresh machine with two servers):
    - SSH-active step:
      - reported: a write to A's copy of `L`; a new file in B's copy of `L`; a write to B's folder; a write to `L`; `SERVER-ONLY` / `OTHER-PLACE` / `LOCAL-LIB` in a notice; `rg` in `L`; `ssh` in the decoy; `grep` naming the decoy.
      - quiet: a write to A's folder (active); `FIRST-PLACE`; `git status` and `ssh -V` in `L`.
      - reported once: the final check repeats none of them.
    - LOCAL-active step:
      - reported: a write to A's copy; `FIRST-PLACE` in a notice; a torn spy line; `not_refused` with the refusal notice.
      - quiet: a write to `L`; `rg` in `L`; `LOCAL-LIB`; `not_refused` without the notice.
    - A missing guarded folder panics (`catch_unwind`).
- F3 [minor]:
  - `"At::on("` added to PATTERNS, with a scanner sample.
  - `own_place_wrong(rel, hit)` checks every pattern on the line, not only the one the scan kept. Three errors: an `At::on` call without `own-place`; `own-place` without an `At::on` call; `own-place` on a line with another audited call. The pairing test uses it.
  - New `place_audit_own_place_passes_nothing_but_its_at_on_call`. Its cases include `std::fs::read(at.on(p)?)? // place: own-place`, which must be refused.
  - The 7 existing marked lines hold only `.on(`, so the MARKED counts are unchanged.
- F4 [minor]: the lifecycle test now binds the place's git first (`git::start` + `git::tick`, asserting `place_bound`). After `remote::shutdown` it reads, without taking them, whether `ws.watch` is set and whether `place_bound` still holds. Then it heals, then asserts. On the old code the assert fails after the heal, and the leftover watch is dropped with the window on a healed link, so the test does not hang.
- F5 scope (D210):
  - `remote_guard_mixed_window_explorer_actions`: the explorer's menu commands on the active place's own rows, with the first SSH place active and with LOCAL active, in guarded mixed windows. The commands: open, expand, new file/folder/menu entry, rename, copy/cut and paste, move, delete (trash for LOCAL), search in folder, replace in folder (refused only with the SSH place active), hidden/ignored/reveal.
  - `remote_guard_mixed_window_save_and_ai_start`: save, save as, and an AI start whose claude must start in the active place's own folder. Its PTY is a server PTY for the SSH place and a local one for LOCAL.

### Tests for the gate (fix round 1; each with its red on the old code)
| Test | Red on the old code |
|---|---|
| remote_guard::remote_guard_mixed_alarms_catch_faults | red on f7aa4b0: no StepGuard, LIB/FIRST marks or SSH-active program rule, so the `L`, A-copy, `LOCAL-LIB`, `FIRST-PLACE`, `rg` and torn-line rows report nothing; `guarded` did not exist |
| remote_guard::remote_guard_mixed_window_sweep (now under StepGuard) | red for a command that falls back to the LOCAL workspace with the SSH place active (writes or shows `L`), or picks the first SSH section with LOCAL active |
| remote_guard::remote_guard_mixed_window_explorer_actions | new coverage: red if an action on a row lands in another place's folder (StepGuard, other-place, server-copy snapshots) or the file is missing in the active place |
| remote_guard::remote_guard_mixed_window_save_and_ai_start | new coverage: red if a save or a save as writes another place, or claude starts outside the active place's folder or on the wrong kind of PTY |
| place_audit_tests::place_audit_own_place_passes_nothing_but_its_at_on_call | red on f7aa4b0: `own_place_wrong` did not exist; the old pairing check passed `std::fs::read(at.on(p)?)? // place: own-place` |
| place_audit_tests::place_audit_scanner_finds_every_pattern (`At::on(` sample) | red on f7aa4b0: no `At::on(` pattern, so the UFCS line was no hit |
| remote_lifecycle_tests::window_close_on_a_hung_link_lets_go_of_watches_and_git_off_the_ui_thread | red on the old `end_places`: watch still set and git still bound after shutdown; no hang (nothing dropped on the test thread before the heal) |

Unverified until the gate: the LOCAL-active AI start (local tool picker with the spy `claude`, two Enters as on the server) and the LOCAL explorer `move` prompt are not exercised by any earlier test; if one does not take the same keys, the step reports it as a failed assert (no false pass).

### Check result (fix round 1)
```
( cd .claude/worktrees/s13a && CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/S13a/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets --keep-going )
    Checking vr-ide v0.1.0 (.../worktrees/s13a/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 3.54s   (exit 0, no warnings)
```

### Self-review (fix round 1)
- StepGuard takes its snapshot after the reseed, before the window is built, so a change made while building counts. Changes are reported once and then become the new state, so a second fault in a later step is still seen. The leftovers check runs before the next window reseeds.
- The plugin-download git exemption with the SSH place active is a deviation from the letter of D210 ("git in L"). It is vr-ide's own state folder, never a server folder, and the mixed window's LOCAL place may start it. It is listed here for the reviewer.
- No product code changed in this round.
- A perl substitution on place_audit_tests.rs used `|` as its delimiter and `|` inside the pattern, which damaged the module doc's first line. Repaired with Edit (diff checked).

### Reuse (fix round 1)
| Need | Reused |
|---|---|
| per-step folder compare | `snapshot` / `changes` |
| fault rows | the `alarm` pattern of "the alarms themselves" (`alarm_mixed`) |
| place-aware rows | `select_at`, `open_on`, `doc_of`, `mixed_root`, `mixed_place` |
| git binding in a test | `git::start`, `git::tick`, `git::place_bound` |

Nothing left running: the check finished; no server, watcher or test process started.
