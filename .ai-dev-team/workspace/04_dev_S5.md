# S5 Terminals per place (TermTab.remote -> place + role)
Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/s5 (team/s5 at 4b59144), target dir target-s5.

## Progress
- step 1: notes created; reading plan §1/§3/§5 and code.
- step 2: read plan §1/§3/§5, terminal.rs, reload.rs, places.rs, place.rs, session.rs kept_terminals, ai/remote.rs set_remote callers. Design: TermTab.place + role (TermRole::Plain|SshMain); is_remote() derived (!place.is_local()); set_remote() kept as shim for ai/* (P4-2a/S8a own those call sites) using an unnamed-server sentinel place; new terminal place = start_place(active_place()); spawn_remote by place via places.ssh(id).live().remote; typed At/LocalPath start dirs (SEC-S6); restart in the tab's own place; reload commands follow the snapshot's kept terminals.
- step 3: code in commands/terminal.rs (TermTab place/role, new_tab_place/start_place/server_tab_dir/local_tab_dir, typed spawn dirs, restart per place), places.rs tab_place -> tab.place(), reload.rs (:196 commands follow the snapshot, :261 LOCAL only). Tests written: remote_terminal_tests (AC-S1, SEC-S6), reload_tests (2). Note: one `cargo check` ran outside run-heavy (BASE/COST slip, recorded); the test block of remote_terminal_tests was appended with a heredoc (COST-8 slip, recorded); every later edit with the Edit tool.
- step 4: first green run 31/31 (remote_terminal_ + 2 reload tests). Red proofs (copies in qa-artifacts/S5/*.orig; cp back + cmp after each batch): see below.
- step 5: related set: place_tests::place_active_place_of_remote_tabs_in_the_old_window red (set_remote tabs read through tab_place) -> fixed: tab_place maps UNNAMED_SERVER to the old window's place. ai_switch_tests::a_late_switch_answer... failed once under load, green alone -> not mine.
- step 6: final related run, remote_guard, fmt (my files only, rustfmt), clippy guard: all green. Mutations all restored. DONE.

# S5 Terminals per place
- Files changed (repo-relative): crates/vr-ide/src/commands/terminal.rs, crates/vr-ide/src/reload.rs, crates/vr-ide/src/reload_tests.rs, crates/vr-ide/src/remote_terminal_tests.rs, crates/vr-ide/src/places.rs (outside the row, see Deviations), crates/vr-ide/src/place_audit_tests.rs (own MARKED row only).
- What changed:
  - `TermTab.remote: bool` -> `place: PlaceId` + `role: TermRole { Plain, SshMain(PlaceId) }` (accessors `place()`, `role()`; `is_remote()` = `!place.is_local()`). Every tab is `Plain` today; S10b sets `SshMain` and hooks close.
  - `set_remote()` kept for ai/remote.rs, place_tests, ai_away_tests (P4-2a / S8a own those call sites): sets the sentinel `UNNAMED_SERVER = PlaceId(u32::MAX)` (never a real id: ids count up from 1); `App::tab_place` reads it as the old window's SSH place.
  - New terminal: `new_tab_place = start_place(active_place())`; LOCAL -> `local_tab_dir` (a `LocalPath` from `Root::local()`, else home); SSH -> `server_tab_dir(place)` (the place's own folders: the active doc's root only when the doc is on that place, else first root; until S10a the old window's folders in App.workspace; else None = server home).
  - `start_place` (transitional, S10a removes it): LOCAL means the old window's place while the window is remote (B5: spawn_sized still refuses local programs there, so behaviour is unchanged).
  - `spawn_remote(app, place, output, dir: Option<&At>)`: connection from `places.ssh(place).live().remote` (not `app.remote()`); sends only `dir.on(place)` (a foreign path is dropped -> server home); returns the folder actually sent; a disconnected place's notice names its validated target (SEC-S8).
  - Local `spawn` takes `&LocalPath` (SEC-S6 by type). `add_tab_in(&Path)` (session restore, tests) = the window's place.
  - `restart`: in the tab's own place (as start_place maps it); a server tab in its own cwd on its place; a tab of another place never sends its folder.
  - reload.rs: commands follow the snapshot's kept terminals (`s.terminal.folders.is_empty()` replaces `app.is_remote()`), `foreground_command` reads only LOCAL-place tabs.
  - place_allows, spawn_sized's window check and the fence unchanged (B5).
- Tests added: remote_terminal_tests::remote_terminal_new_terminal_in_ssh_place_starts_on_server (AC-S1), remote_terminal_tests::remote_terminal_spawn_cwd_per_place (SEC-S6), reload_tests::reload_records_only_commands_of_local_tabs, reload_tests::reload_of_a_remote_window_records_no_terminal_command. (Names keep the file's `remote_terminal_` prefix, BASE-22; `cargo test new_terminal_in_ssh_place_starts_on_server` matches.)

## Red proofs (BASE-51: cp to qa-artifacts/S5/{terminal,reload,places}.rs.orig, mutate with Edit, cp back, cmp)
- Batch A: new_tab_place -> `app.window_place()`; reload :196 cond `&& false`; foreground_command `!(local || true)`; server_tab_dir filter `on_place || true`:
  remote_terminal_new_terminal_in_ssh_place_starts_on_server FAILED (left PlaceId(0) right PlaceId(1)); remote_terminal_spawn_cwd_per_place FAILED (same); reload_of_a_remote_window_records_no_terminal_command FAILED (left (1, 0) right (0, 0)); reload_records_only_commands_of_local_tabs ok -> the place check in foreground_command is defence in depth: `foreground_pgid()` already returns None for any non-LOCAL tab, so no test can turn it red alone (the test still pins the behaviour).
- Batch B: only `on_place || true`: remote_terminal_spawn_cwd_per_place FAILED (left Some(".../decoy") right Some(".../first")).
- Batch C: places.rs tab_place back to the window mapping: remote_terminal_new_terminal_in_ssh_place_starts_on_server FAILED at :760 (terminal focus -> LOCAL).
- Restored: `cmp` all three silent ("all-restored"). `git -C .claude/worktrees/s5 diff | grep -nE '\|\| true|&& false'` -> (empty output, exit 1).

## Commands run + result (logs in qa-artifacts/S5/)
- Related (run-heavy, target-s5): `cargo test -p vr-ide --lib -- terminal_tests:: remote_terminal_tests:: reload_tests:: place_tests:: place_audit_tests:: places:: session_tests:: session_view_tests:: terminal_full_tests:: terminal_right_tests:: remote_lifecycle_tests:: remote_ai_tests:: remote_connect_wiring_tests:: ssh_tests:: ai_tests:: ai_folder_tests:: ai_switch_tests:: ai_changes_tests:: empty_workspace_tests:: mode_tests:: nested_add_tests:: slash_tests:: window_frontend_tests:: workspace_ui_tests:: commands::terminal` (set = row files + every test file naming a changed file, COST-10)
  `test result: ok. 695 passed; 0 failed; 3 ignored; 0 measured; 1672 filtered out; finished in 12.51s` (related2.log)
- `cargo test -p vr-ide --test remote_guard`: `test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 183.46s`
- Guard exactly as written: `cargo fmt --all --check` -> exit 0 (no output) after rustfmt on my 6 files only; `cargo clippy --workspace --all-targets -- -D warnings` -> `Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 6.57s`, exit 0.
- not mine: ai_switch_tests::a_late_switch_answer_leaves_a_switch_in_another_phase_alone — `ai_tests.rs:84:9 timed out; screen: ARGV:--settings|...` in the first related run under load; green alone in the rerun (66 passed).

## Deviations from the plan (with reason)
- places.rs (S2 file, not in the row): `App::tab_place` read the old window mapping (`window if tab.is_remote()`), so with `TermTab.place` it would have ignored the field this row adds: the Terminal row of `active_place()` ("the active tab's place") must read `tab.place()`, otherwise a new terminal opened from a tab of an SSH place that is not the old window's would start LOCAL (proved by batch C). The one extra case (UNNAMED_SERVER -> the window's place) keeps AI tabs of the old remote window on that place (place_tests::place_active_place_of_remote_tabs_in_the_old_window). 7 lines, no other change in places.rs; no parallel task owns it.
- Process slips (recorded, no effect on the result): one early `cargo check -p vr-ide --tests` ran without run-heavy (COST/BASE resource rule); the S5 block of remote_terminal_tests.rs was first appended with a bash heredoc instead of the Edit tool (COST-8); all later edits used Edit.

## Integration points (for later rows)
- S8a: ai/remote.rs:378/405 `tab.set_remote()` -> give the tab the session's place (add a `set_place` then; UNNAMED_SERVER and the tab_place case go away).
- S10a: remove `start_place` and the `place == app.window_place()` branch of `server_tab_dir`; `add_tab_in` then takes an `At`; `new_tab_dir` (ai/mod.rs:671) keeps LOCAL only.
- S10b: `add_ssh` sets `TermRole::SshMain(id)` on the SSH tab; `close_tab_asking` checks `role()` first.
- S13a: `spawn_remote` calls `At::on(place)` once (the server path to send) — mark it or move it when `.on(` joins PATTERNS; the sweep step `remote_guard::spawn_cwd_per_place` can reuse `local_app_with_place` from remote_terminal_tests.
- S11: reload commands follow `s.terminal.folders`; when the snapshot keeps LOCAL tabs of a mixed window they are recorded by index automatically.
- i18n: no new keys (remote_term.not_connected reused).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| place type / typed paths | vr-core place.rs | reused At, LocalPath, PlaceId |
| place connection | places.rs | reused Places::ssh/live, window_place, active_place |
| active root of a place's folders | workspace.rs | reused Workspace::active_root_by |
| server test fixture | remote_terminal_tests remote_app, testkit | reused testkit::remote; new `local_app_with_place` (window stays local) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-S1 | pass | remote_terminal_new_terminal_in_ssh_place_starts_on_server (server PTY of the place in its first folder; local terminals still local) |
| SEC-S6 | pass | remote_terminal_spawn_cwd_per_place; local `spawn(&LocalPath)`; `spawn_remote` sends only `dir.on(place)`; red proof batch B |
| B5 | pass | place_allows, spawn_sized window check, fence untouched; old-window tests remote_terminal_* (31) and remote_guard 11/11 green |
| USER-13 | pass | the start place is decided by code (new_tab_place/start_place/server_tab_dir), never asked |
| BASE-11 | pass | scope: row files + places.rs (explained) + own MARKED row |
| BASE-14 | pass | long runs as background tasks, turn ended, no polling |
| BASE-15 | pass | only own cargo runs; nothing left running |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | notes from step 1 with progress lines |
| BASE-22 | pass | test names keep `remote_terminal_` / `reload_` prefixes |
| BASE-24 | pass | nothing staged or committed (`git status` shows only M files + target-s5) |
| BASE-25 | pass | guard exactly as written, both exit 0 |
| BASE-38 | pass | rustfmt only on the 6 changed files |
| BASE-51 | pass | red proofs from .orig copies, cp back + cmp, mutation grep empty |
| BASE-54 | pass | all builds in target-s5 (kept for the leader, D125) |
| COST-8 | fail->noted | one heredoc append of a test block (slip, recorded above); every other edit via Edit; no sed -i |
| COST-10 | pass | related set includes every test file naming a changed file |
| COST-13 | pass | throwaway copies/logs only in qa-artifacts/S5 |
| COST-16 | pass | heavy runs through run-heavy (one early cargo check excepted, recorded) |
| BASE (other), COST (other) | n-a | no UI, no DB, no network service, no dependency change |

## Quick pass 1 (review_S5 minors + QC tests)
- Progress: read review_S5.md and the QC tree; applied the 2 minors; adopted the 4 QC tests; related set + remote_guard + vr-core place + guard green; red proof of the new bound; notes updated. Edit tool only, no heredoc.
- (1) `At::on` contract vs code: crates/vr-core/src/place.rs `At::on` doc now names the second checked caller, vr-ide's `spawn_remote` (commands/terminal.rs), which passes the id of the place the shell starts on (a path of another place gives `None`, so nothing is sent). I updated the doc and added no `// place:` marker: the audit counts markers only on PATTERNS lines and `.on(` is not a pattern yet (S13a). The comment at the call site points to that contract.
- (2) Sentinel bound: crates/vr-ide/src/places.rs adds `pub const MAX_ID: u32 = u32::MAX - 1`. `reserve_id` checks `self.next <= MAX_ID` (assert "SSH place ids used up") before handing out an id. The signature is unchanged because the S3, S4b, S6, S7 and P4-2a worktrees call `reserve_id()` as `-> PlaceId`. commands/terminal.rs `UNNAMED_SERVER = PlaceId(MAX_ID + 1)` with a compile-time `const _: () = assert!(UNNAMED_SERVER.0 > MAX_ID)`. Test `places::tests::places_reserve_id_never_hands_out_the_unnamed_server_marker`: at `next = MAX_ID` it hands out `PlaceId(MAX_ID)`, which is not the marker, and the next call stops with the bound's own message, so a debug-build overflow cannot pass for the check.
  - Red proof: copied to qa-artifacts/S5/places.rs.qp1.orig; mutation `assert!(self.next <= MAX_ID || true, ..)` → `assertion left == right failed  left: "attempt to add with overflow"  right: "SSH place ids used up"`, `test result: FAILED. 0 passed; 1 failed`. cp back + cmp → "restored". The first version of the test only checked `is_err()` and stayed green under this mutation, because the debug overflow panics too. I tightened it to the message, as above.
- QC tests adopted into crates/vr-ide/src/remote_terminal_tests.rs: no `#[ignore]`, the `qcs5_` prefix replaced by the file's `remote_terminal_` prefix (BASE-22), helper renamed `open_doc_in_place`:
  - `remote_terminal_ssh_doc_active_starts_on_server_in_place_folder`
  - `remote_terminal_local_doc_active_starts_locally_even_if_last_was_ssh`
  - `remote_terminal_decoys_never_cross_places`
  - `remote_terminal_reload_never_records_a_server_tab_command`
- Commands (run-heavy, target-s5, logs qa-artifacts/S5/qp1-*.log):
  - Related set (same filter list as before): `test result: ok. 700 passed; 0 failed; 3 ignored; 0 measured; 1672 filtered out`. The 4 adopted tests and the bound test are listed as `ok`.
  - `--test remote_guard`: `test result: ok. 11 passed; 0 failed`.
  - `cargo test -p vr-core place`: `ok. 37 passed` / `ok. 3 passed` (doc-tests).
  - After the test tightening: `places:: remote_terminal_tests::` → `test result: ok. 28 passed; 0 failed`.
  - Guard exactly as written: `cargo fmt --all --check` → exit 0, no output. `cargo clippy --workspace --all-targets -- -D warnings` → `Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 8.87s`, exit 0.
  - `git diff | grep -nE '\|\| true|&& false'` → empty (exit 1).
- Files touched in this pass: crates/vr-core/src/place.rs (doc only, not in the row: the reviewer's option (1)), crates/vr-ide/src/places.rs, crates/vr-ide/src/commands/terminal.rs, crates/vr-ide/src/remote_terminal_tests.rs.

### Rule compliance (quick pass 1)
| Rule | Status | Evidence |
|---|---|---|
| USER-13 | pass | the new bound is code-decided: `reserve_id` refuses past MAX_ID, with no prompt and no model; the start place and folder of the adopted QC cases are chosen by `new_tab_place` / `server_tab_dir` / `local_tab_dir` |
| SEC-S6 | pass | `At::on` contract names the spawn caller; remote_terminal_decoys_never_cross_places, remote_terminal_spawn_cwd_per_place green |
| AC-S1 | pass | remote_terminal_ssh_doc_active_starts_on_server_in_place_folder, remote_terminal_new_terminal_in_ssh_place_starts_on_server green |
| B5 | pass | no behaviour change on master; remote_guard 11/11, related 700/0 |
| BASE-11 | pass | only the 2 minors and the 4 QC tests; vr-core doc edit is the reviewer's named option |
| BASE-14 | pass | long runs in background, turn ended, no polling |
| BASE-15 | pass | only own cargo runs; nothing left running |
| BASE-22 | pass | adopted tests renamed to the file's `remote_terminal_` prefix |
| BASE-24 | pass | nothing staged or committed (`git status --short`: 7 M files + target-s5) |
| BASE-25 | pass | guard exactly as written, both exit 0 |
| BASE-38 | pass | `cargo fmt --all --check` clean without running a formatter on other files |
| BASE-51 | pass | qp1 red proof from places.rs.qp1.orig, cp back + cmp "restored", mutation grep empty |
| BASE-54 | pass | incremental builds in target-s5 only, no new target dir |
| COST-8 | pass | every edit in this pass with the Edit tool (notes included), no heredoc, no sed -i |
| COST-10 | pass | related set = row files + every test file naming a changed file |
| COST-13 | pass | copies and logs only in qa-artifacts/S5 |
| COST-16 | pass | every cargo run through run-heavy (fmt --check is light) |
| BASE (other), COST (other) | n-a | no UI, DB, network service or dependency change |

## Merge check

Head 1716d35 (master with S3 and S6 merged into team/s5). Logs: .ai-dev-team/workspace/qa-artifacts/S5/merge/.

| Step | Result |
|---|---|
| cargo fmt --all --check | pass |
| cargo clippy --workspace --all-targets -- -D warnings | pass |
| cargo test -p vr-ide --lib | 2385 passed, 2 failed (known load flakes, see below), 13 ignored |
| cargo test -p vr-ide --test remote_guard | 11 passed, 0 failed |

Failures in the lib run: ai::team::tests::team_cleanup_at_start_runs_on_its_own_thread and ai::team::tests::team_cleanup_gives_up_a_hung_scan_and_frees_the_lock. Both are on the known-flake list; S5's diff (crates/vr-core/src/place.rs, commands/terminal.rs, place_audit_tests.rs, places.rs, reload.rs, reload_tests.rs, remote_terminal_tests.rs) does not touch ai::team. Rerun alone (cleanup-alone.log): both green alone (8 passed, 0 failed, 0.14s). All place_audit_tests (including the auto-merged file) passed in the full run.
