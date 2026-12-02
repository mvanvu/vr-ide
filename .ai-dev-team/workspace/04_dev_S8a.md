# S8a AI sessions per place
Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/s8a (team/s8a from master ce66408), target dir target-s8a.

## Progress
- step 1: notes created; read plan (all), spec Track S/T, D125–D143, 04_dev_S5 / P4-6 / P4-2a notes.
- step 2: read ai/{mod,picker,remote,restore,switch}.rs, ui/ai_view.rs, places.rs, place.rs, terminal.rs (S5 helpers), team_start.rs (needs_check), remote_ai_tests.rs. Design: the place of a new session = `term::start_place(app, app.active_place())` decided once (picker keeps it in `Picker.place`); a session's place afterwards = its tab's (`set_place`), mapped by `start_place` (B5: in the old remote window LOCAL still means the window's place). Server lookups per place (`remote_tools: BTreeMap<PlaceId, Lookup>`). `UNNAMED_SERVER` / `set_remote` removed. Warm build started (target-s8a).
- step 3: code: ai/mod.rs (new_place, session_place, place_ws, start_at, open_picker_in, open_new_in, spawn_kind_in, start_program(place) refusal, restart/restart_in/add_folder/open_second/ask_remove_picked by place), ai/picker.rs (Picker.place, build_in, FolderStep::build_in, asks_folder_in, sync polls every place), ai/remote.rs (per-place lookup, host/ask/poll/notice_missing/open_tool/act/start/spawn/restart take the place, `set_place`), ai/switch.rs (tick skips SSH sessions; run passes the place), ui/ai_view.rs (exited line, notes, folder text by place), places.rs (AI row of active_place, tab_place, MAX_ID gone), commands/terminal.rs (UNNAMED_SERVER/set_remote gone → set_place; start_place pub; server_root), i18n [ai_place]. Test call sites of set_remote: place_tests, ai_away_tests, reload_tests, remote_ai_tests. Build green (`--no-run`).
- step 4: tests written in remote_ai_tests.rs (S8a block); first related run started.
- step 5 (agent 2): child fix in remote_ai_tests.rs: the local part types `claude @work` (child_dirs makes account `work`; D63 a start names one). Test-only; no assertion changed.
- step 6: the child then failed on a missing `--plugin-dir`: notice "state folder … is writable by group or others" (child_dirs made `state` with the umask). Fix: child_dirs creates `state` 0700 like the in-process fixtures; the plugin-dir assertion message now also prints the notices. remote_ai_tests: 24 passed, 0 failed, 3 ignored.
- step 7: red proofs (a)–(g) done (see Red proofs). Two test gaps closed: picker-New on an SSH place (child), and the server folder in the status (in-process).
- step 8: related set (run-heavy, filters remote_ai_tests ai_tests ai_switch_tests ai_team_tests ai_away_tests ai_folder_tests ai_account_tests ai:: place_tests places:: place_audit remote_terminal_tests reload_tests nested_add_tests i18n slash_tests): 806 passed, 1 failed, 4 ignored. The failure was `ai_switch_tests::a_team_tab_switches_with_the_plugin_dir_and_resumes_without_the_first_prompt`, "timed out" at ai_tests.rs:84. The screen already showed the expected argv (`--plugin-dir … --resume <id>`, ACCT:personal). Rerun alone: 1 passed in 0.81s. Load timing, not S8a: a local team tab, whose path the diff does not change. The full lib run below runs it again.

## Status: DONE (agent 2, continued from the hand-over below). Changes unstaged in the worktree; nothing committed.

## HAND-OVER (agent 1)
Handed over at the leader's request (context limit). The worktree is unstaged and nothing is committed. The code builds (`--no-run` exit 0, before the S8a test block and the `ask` change were added). The first test run is still going (see Commands).

### Done, file by file (repo-relative)
- crates/vr-ide/src/ai/mod.rs: new helpers in the "places" section:
  - `new_place` = `term::start_place(app, app.active_place())`
  - `session_place` = `start_place(tab.place())`
  - `place_of(i)`
  - `place_ws(place)`: LOCAL and the old window use `App.workspace`; any other place uses its own `ws`.
  - `start_at(place)`; `start_folder` = `start_at(LOCAL)`.
  - Other changes:
    - `reveal` and `open_picker`/`open_picker_in` build the picker on the place.
    - `open_tool` dispatches by `new_place`.
    - `open_new`→`open_new_in(place)`: no snapshot check for an SSH place.
    - `spawn_kind`→`spawn_kind_in(place)`: an SSH place goes to `remote::spawn(place)`.
    - `start_program(place)` refuses a non-LOCAL place with `ai_place.not_local`. The old `app.is_remote()` → `kind.without_plugin()` strip in `start_run` is removed (unreachable now).
    - `restart` skips the check for an SSH session.
    - `restart_in` dispatches by the session's place.
    - In the picker, Enter uses `p.place` and `open_second` uses the picker's place.
    - `add_folder`: the old window place opens `server_picker`. Another SSH place gets the `ai_place.add_folder_in_section` notice (S10a adds a per-place server picker).
    - `ask_remove_picked` and `refresh_folder_step` use the picker's place.
    - `remote_tools` is now a `BTreeMap<PlaceId, Lookup>`.
    - Left unchanged on purpose: `add_folder_picked` and `roots_changed` still call `app.is_remote()`. They work on the window's `App.workspace` roots and belong to S10a.
- crates/vr-ide/src/ai/picker.rs:
  - `Picker.place`; `build_in(place, …)`, with `build`/`build_for` = LOCAL.
  - `FolderStep::build_in` and `asks_folder_in`.
  - Open counts include only sessions of the same place.
  - `sync` polls every place's lookup and rebuilds with `old.place`. It returns `answered` from the local branch too.
- crates/vr-ide/src/ai/remote.rs: every function takes the place: `lookup`, `remote_of`, `host` (validated target, else the sanitized host), `ask`, `poll` (all places), `notice_missing`, `open_tool`, `act`, `start`, `spawn` (8 args, with an allow), `restart`. The tab uses `set_place(place)`. `ask` on a place with no connection records the failure "not connected" instead of showing "Looking up…" forever.
- crates/vr-ide/src/ai/switch.rs: `tick` skips sessions of SSH places one by one, where before it returned early for the whole window. `run` passes the session's place to `start_program`.
- crates/vr-ide/src/ui/ai_view.rs:
  - The exited line uses the session's place.
  - Picker notes and the folder-step test use `pk.place`.
  - `folder_text(app, place, path)` uses that place's server home. Without a connection it shows the whole path, sanitized.
  - The status bar uses the session's or picker's place.
- crates/vr-ide/src/places.rs:
  - The AI row of `active_place` is the active session's `session_place`.
  - `tab_place` = `tab.place()`.
  - `MAX_ID` is removed. `reserve_id` uses `checked_add` and stops with "SSH place ids used up" instead of wrapping.
  - Test renamed to `places_reserve_id_stops_instead_of_wrapping`.
- crates/vr-ide/src/commands/terminal.rs:
  - `UNNAMED_SERVER` and `set_remote` removed; replaced by `set_place(place)`.
  - `start_place` is now `pub(crate)`.
  - New `server_root(app, place)`; `server_tab_dir` wraps it.
- crates/vr-ide/src/i18n/en.toml and vi.toml: own block `[ai_place]` with `not_local` and `add_folder_in_section`.
- Test call sites of the removed `set_remote`:
  - place_tests.rs: `fake_tab(PlaceId)`.
  - ai_away_tests.rs:624 and reload_tests.rs:584: `set_place(places.test_add("devbox"))`.
  - remote_ai_tests.rs: `fix()` helper for the window lookup, plus `set_place(window_place)`.
- crates/vr-ide/src/remote_ai_tests.rs:
  - The old AC-T11 test is renamed `remote_ai_old_window_sessions_get_no_plugin_dir` (kept for B5 until S10a).
  - New S8a block:
    - fixture `local_ai_app_with_place`
    - `open_doc_in_place`, `fake_session_on`
    - `remote_ai_starts_in_session_place`, with child `remote_ai_child_session_place` (fake claude; SSH start args `--base` only, server pwd, restart with `--continue`, AI focus place, picker place, local start with `--plugin-dir`)
    - `remote_ai_sessions_get_no_plugin_dir` (AC-T11 in the place model)
    - `remote_ai_picker_follows_the_place`
    - `remote_ai_lookup_is_per_place`
    - `remote_ai_active_place_is_the_session_place` (exited lines per place, switch `tick` skip, picker place)

### Left from the row
1. Get the first related run green: `remote_ai_tests places:: place_tests`. None of the new tests has run yet, so expect fixes.
2. Red proofs, none done yet. For each, copy the file to qa-artifacts/S8a/*.orig, mutate one thing, cp it back, then `cmp`:
   - (a) `spawn_kind_in` ignores the place → `remote_ai_starts_in_session_place` / `_get_no_plugin_dir`
   - (b) `restart` without the place check → `_get_no_plugin_dir`
   - (c) the places.rs AI row back to `window_place()` → `_active_place_is_the_session_place`
   - (d) `Picker::build_in` ignores the place → `_picker_follows_the_place`
   - (e) one shared lookup / `ask` without the failure → `_lookup_is_per_place`
   - (f) the switch skip removed → `_active_place_is_the_session_place`
   - (g) `folder_text` / `exited_lines` back to `app.is_remote()` → the active-place test
3. Related set: remote_ai_tests, ai_tests, ai_switch_tests, ai_team_tests, ai_away_tests, ai_folder_tests, ai_account_tests, ai::, place_tests, places::, place_audit, remote_terminal_tests, reload_tests, nested_add_tests, i18n, slash_tests.
4. Then `--test remote_guard`, one `cargo test -p vr-ide --lib`, the guard as written, and `git diff -U0 | grep -nE '\|\| true|&& false'`.
5. place_audit: the `MARKED` counts should be unchanged (the ai/mod.rs `guarded` marker was kept). Verify.
6. Rule table in these notes: USER-13, SEC-S1..S9, B5, D125, D131, AC-T11, BASE/COST.

### Decisions (user away)
- B5: in an old remote window, `start_place` maps every session to that window's place, LOCAL leftovers included. Behaviour there stays as before, and only a local window can hold sessions of several places.
- The picker keeps the place it was opened for. Moving the focus later does not move the start.
- `start_program` refuses a non-LOCAL place outright (no local program for a server session), instead of only stripping the plugin.
- Server lookups are kept per place. A place with no connection reports "not connected".
- Restored sessions stay on the window's place (the session file keeps no server session), so restore.rs is unchanged. `capture_view`/`restore_view` keep `app.is_remote()` (team view, S8b/S10a).
- team_start.rs is not edited: SSH sessions never reach `needs_check`, because mod.rs dispatches first.
- Reuse: I wrote my own fixture instead of reusing S5's `local_app_with_place`, because that one is private and its `Server` type differs.

### Red proofs (agent 2; copies in qa-artifacts/S8a/*.orig, each restored with cp and checked with cmp = identical)
- (a) `spawn_kind_in` ignores the place (`let place = PlaceId::LOCAL`): at first the two named tests stayed green, since `/ai claude` on an SSH place goes through `remote::open_tool`, not `spawn_kind_in`. The old-window child flow went red (remote_ai_tests.rs:764, "a session of an SSH workspace runs on its server, never as a program on this machine"). Test gap closed: the S8a child now also starts New from the place's picker (Enter, Enter) and asserts `--base` only, the server pwd and the place's tab. Rerun: red at remote_ai_tests.rs:1100 (`FAKE args:--settings …/ai-usage/… --base|`, a local start).
- (b) `restart` without the place check: `remote_ai_sessions_get_no_plugin_dir` red at :1158 "no snapshot check". The child was red at :1079, same message.
- (c) places.rs AI row → `window_place()`: `_active_place_is_the_session_place` red at :1265 (left 0, right 1). The child was red at :1090.
- (d) `Picker::build_in` → `start_place(app, LOCAL)`: `_picker_follows_the_place` red at :1189 (left 0, right 1).
- (e1) one shared lookup (`values().next()`): `_lookup_is_per_place` red at :1238 (rows = bob's claude).
- (e2) `ask` without the "not connected" answer: red at :1240 (frame shows "Looking up AI tools on alice@other…").
- (f) the switch skip removed: red at :1279 `!switch::tick(..)`.
- (g1) `exited_lines` back to `app.is_remote()`: red at :1271 (shows `/opt/local-only/bin/claude --base --continue`).
- (g2) `folder_text` back to `!app.is_remote()`: at first no test covered it. Added to `_active_place_is_the_session_place`: a server session root under this machine's HOME is shown whole, never `~/…`. Green as written, red under the mutation at :1282 (status `~/s8a-server-proj`).

### Commands
- Warm build (run-heavy, `--no-run`): exit 101 while the edits were half done (expected).
- Rebuild (run-heavy, `--no-run`): exit 0.
- Related run b4xs80k2f (run-heavy, `cargo test --manifest-path …/s8a/Cargo.toml --target-dir …/target-s8a -p vr-ide --lib -- remote_ai_tests places:: place_tests`): still running at hand-over. Its result is added below if it ends before I stop.
- Result of b4xs80k2f: 62 passed, 1 failed, 3 ignored. Every in-process test passed, including the 4 new in-process S8a tests, places::, place_tests and the old-window remote_ai tests (B5).
  - The one failure is `remote_ai_starts_in_session_place`. The child failed at remote_ai_tests.rs:1095 with `Err("/ai: claude has accounts; name one: @work")`.
  - By then every server part of the child had passed: SSH start args `--base` only, server pwd, the place's tab, the lookup keyed only by the place, the Enter-restart with `--continue`, the AI focus place and the picker place.
  - Cause: child_dirs makes a claude account `work` in the state folder, so the local `/ai claude` must name an account.
  - Fix for the next agent (test only): in the child, type `/ai claude @work`, or point `app.ai.state_dir` at a fresh 0700 state folder with no accounts for the local part (the plugin fixture needs a state folder). Then rerun.

### Notes for S10a (formerly the open questions; decided, user away)
- Per-place folder add: `ai/mod.rs::add_folder`, on an SSH place other than the old window's place, shows only the `ai_place.add_folder_in_section` notice. S10a must give each place its own server folder picker (the add goes into that place's `SshWorkspace.ws`) and replace the notice with it. On master this cannot be reached (B5: no SSH place sits beside a local window), so S8a leaves it as a notice.
- app_workspace.rs:612 rebuilds the open picker on the window's place after a root change (`Picker::build`, LOCAL). S10a must rebuild with `Picker::build_in(app, p.place, …)`, so that a picker opened for an SSH place stays that place's. `picker::sync` already keeps `old.place`.
- `add_folder_picked` and `roots_changed` (ai/mod.rs) still decide by `app.is_remote()` on the window's roots; they go with the per-place folder add above.
- `spawn_session` is now `#[cfg(test)]` (only tests called it after S8a; `spawn_started` folded into it). Every app start goes through `spawn_kind_in` with its place.

### Commands (agent 2; all heavy ones through run-heavy.sh, `--manifest-path …/s8a/Cargo.toml --target-dir …/target-s8a -p vr-ide`)
- `--lib -- remote_ai_tests` after the child fixes: 24 passed, 0 failed, 3 ignored.
- Red proofs (a)–(g): see above.
- Related set (filters in step 8): 806 passed, 1 failed (load timeout, passes alone: 1 passed), 4 ignored.
- `--lib` full: `test result: ok. 2545 passed; 0 failed; 14 ignored; … finished in 108.52s` (the timed-out test passed here).
- `--test remote_guard`: `test result: ok. 15 passed; 0 failed; 0 ignored; … finished in 250.20s`. That build warned about dead code: `spawn_session` and `spawn_started` were never used outside tests. Fixed (`#[cfg(test)]`, see Notes for S10a).
- Guard after the last edit: `cargo fmt --all --check` first listed reflows in ai/mod.rs, picker.rs, ui/ai_view.rs and remote_ai_tests.rs. I fixed each by hand; the recheck was empty. `cargo clippy --workspace --all-targets -- -D warnings`: `Finished dev profile … in 1m 27s`, no warning. fmt --check again: empty.
- After the fmt and cfg(test) edits: `--lib -- remote_ai_tests ai_account_tests ai_away_tests`: 60 passed, 0 failed, 3 ignored. `--lib -- place_audit picker ai_view`: 106 passed, 0 failed (place_audit `MARKED` unchanged: `ai/mod.rs guarded 2`, `local-state 2`).
- `git diff -U0 | grep -nE '\|\| true|&& false'`: empty.
- Disk: 42 GB free at start, 39 GB later (floor 22 GB).
- Nothing left running: every background task ended on its own, and no server, watcher or browser was started.

## Rule compliance
| ID | Rule | Status | Evidence |
|---|---|---|---|
| USER-13 | "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | pass | Code decides each session's place: `new_place` = `start_place(active_place())` once at start, then the tab's own place (`session_place`). The picker keeps the place it was opened for. Restart, switch, lookup and status all follow the session's place. No model or user choice is involved. Tests: `remote_ai_starts_in_session_place`, `_active_place_is_the_session_place`. |
| USER-11 | "while away no step may stop on a permission prompt … single simple commands, no chains, pipes, heredocs" | pass | Only Read/Edit/Write, single commands and run-heavy. The one pipe is the grep the brief allows. |
| USER-4 | "vr-ide stays self-contained — never change other applications or system settings" | pass | No settings or system files touched. |
| D125 | "QC and reviewers never read the user's real vr-ide account, credential or state stores; they use tests, fixtures or a throwaway HOME" | pass | Tests use tempdir state and HOME (child_dirs, project()). The in-process status test reads only the `HOME` variable to build a path; it opens nothing there. The accounts folder, ~/.claude and ~/.ssh were never read or listed. |
| D131 | "local claude sessions get the workspace grant; SSH-workspace sessions unaffected" | pass | `remote_ai_sessions_get_no_workspace_grant` green. A session of an SSH place goes to `remote::spawn` and never reaches `roots::for_session`. |
| AC-T11 | "a session of an SSH place never waits for a snapshot nor gets `--plugin-dir`" | pass | `remote_ai_sessions_get_no_plugin_dir` (place model) and `remote_ai_old_window_sessions_get_no_plugin_dir` (B5) green. Red proofs (a) and (b). The child asserts `FAKE args:--base|` for the server and `--plugin-dir` for the local start. |
| B5 | "S1–S9 go to master and must be behaviour-neutral there; rewritten `remote_*_tests` keep their old-remote-window cases until S10a" | pass | `start_place` maps every session of an old remote window to that window's place. Old-window remote_ai cases kept and green; `tests/remote_guard.rs` unchanged, 15 passed; place_tests green. |
| SEC-S1 | place confusion (blocker) | pass | The session's place comes from the place, never from `is_remote()`; `start_program` refuses a non-LOCAL place (second guard, seen firing in red proof (a)). Red proofs (a), (c), (g1), (g2). remote_guard green. |
| SEC-S2 | cross-place keys (blocker) | pass | Server lookups are keyed by `PlaceId` (`BTreeMap<PlaceId, Lookup>`). Picker open counts are per place. `remote_ai_lookup_is_per_place`, red proofs (e1) and (e2). |
| SEC-S3 | local-only features (blocker) | pass | On an SSH place `/ai <tool> @acct` is refused with `not_available`. The picker shows no local accounts there (`remote_ai_picker_follows_the_place`, red proof (d)), and no account switch runs (`switch::tick` skip, red proof (f)). |
| SEC-S4 | lifetime (blocker) | n-a | Disconnect and ControlPath belong to S10b. |
| SEC-S5 | restore | n-a | S8a leaves restore.rs alone; the session file keeps no server session (`remote_ai_session_file_keeps_no_server_session` green). |
| SEC-S6 | spawn cwd (blocker) | pass | The server session starts in the place's folder (`FAKE pwd:<server root>`) and the local one in the local root (child test). Restart keeps the place (`--base --continue`, server pwd). |
| SEC-S7 | master isolation | n-a | S10a/S10b. |
| SEC-S8 | displayed names | pass | `remote::host` uses the validated target, else the sanitized server host. `folder_text` is sanitized and shows a server path whole without a connection (red proof (g2)). |
| SEC-S9 | defence in depth (merge gate for team/ssh-ws) | n-a | S8a lands on master. place_audit is green with `MARKED` unchanged and remote_guard is green. |
| BASE-10 | related tests and mapped guards only | pass | Related set, remote_guard, one full `--lib`, guard. |
| BASE-14 | no sleep/poll loops; long commands in the background | pass | |
| BASE-15/COST-9 | stop only what you started; nothing left running | pass | No servers or watchers started; every background run ended. |
| BASE-16 | reuse | pass | Reused `plugin_fixture`, `testkit::remote`, `terminal_tests::draw`, `fake_session` (see Decisions, Reuse). |
| BASE-17 | no SDK install | pass | |
| BASE-19 | notes kept current | pass | |

Counts: pass 18, n-a 4.

## QC adoption, minors and merge check
Tip 2d91496 plus unstaged edits (spawn.rs, en.toml, vi.toml, remote_ai_tests.rs). Nothing staged or committed. Logs: the task output files; `qa-artifacts/S8a/merge/changed.txt` holds `git diff master...HEAD --name-only` (13 files; the unstaged edits come on top).

### QC adoption (crates/vr-ide/src/remote_ai_tests.rs)
- Adopted the `qc_*` helpers (`qc_logger`, `QcBlock`, `qc_blocks`, `qc_starts`, `qc_dirs`) and `mod qc_s8a` with its 4 functions, all assertions kept. The B5 tests from QC's file were not part of the ask and were not adopted.
- `#[ignore]` removed from the 3 tests (`remote_ai_qc_s8a_places_flow`, `_picker_lists_server_folders_only`, `_disconnected_place_one_notice_starts_nothing`). The child `remote_ai_qc_s8a_places_child` keeps its ignore, like every other child here (run_child starts it with `--ignored`).
- strace: `places_flow` looks `strace` up on PATH. Without it, the child runs unspied, every argv/pwd/env assertion still runs, then the test prints "strace is not on PATH: the local-state spy assertions were skipped" and returns before the spy assertions. With it (this machine: /usr/bin/strace), all assertions ran; the test passed with the spy.
- fmt reflows done by hand from `--check`.

### Minors
- Minor 1: `ai_place.not_local` lost its leading "AI: " in en.toml and vi.toml. No test pinned the text (grep over crates/*.rs found only the use at ai/mod.rs:1207). `add_folder_in_section` was not in the ask and still begins with "AI: "; check whether its caller adds a second one in S10a.
- Minor 4: `Kind::without_plugin` (ai/spawn.rs) is `#[cfg(test)]`, doc comment fixed.

### Merge check (all through run-heavy, `--manifest-path`, target-s8a)
- `cargo fmt --all --check`: empty.
- `cargo clippy --workspace --all-targets -- -D warnings`: `Finished dev profile`, exit 0.
- `--lib`: `test result: ok. 2548 passed; 0 failed; 15 ignored; finished in 76.01s` (includes the 3 adopted tests, ok).
- `--test remote_guard`: ok. 15 passed; 0 failed; finished in 295.97s.
- `--test hook_roots`: ok. 9 passed; 0 failed.
- `--test no_vr_team`: ok. 2 passed; 0 failed.
- `git diff -U0 | grep -nE '\|\| true|&& false'`: empty.
- No failures, so no reruns or flake rulings. Free disk 36 GB at start (floor 25 GB).
- Nothing left running: all background tasks ended; no server, watcher or browser started.
