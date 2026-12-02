# Review S10a2 — remove the old remote window; add/open/watch/reload/search/save per place

Branch team/s10a2 @ 6adbb80, diff `team/ssh-ws...team/s10a2` (74 files). Reviewer tools: Bash, Read, Write, Skill, SendMessage, SubagentHandback.

**Verdict: CHANGES_REQUESTED** (2 major, 4 minor). No server path reaching a local API was found; the majors are a parked security guarantee and a lost away toggle.

## Findings

### [major / security medium] tests/remote_guard.rs:1796 and :1876 — SEC-R9 and home-overlap guarantees parked with the S10a3/S11 parts (D162 split too wide)
- `remote_guard_session_keeps_the_server_folder_out_of_roots` is parked whole for S11 (`#[ignore = "S11: …"]`). Only its `[remote]` asserts (:1915-1922) and the recent-row assert (:1940) are S11 work. The notes ([32]) say the safety asserts pass today: roots, tabs, expanded, terminal folders and AI sessions empty (:1911-1914), recent files and stores free of the server folder (:1925-1932), and on restart no root and no decoy opened (:1937-1939). Those asserts, plus the fence and spy run they get under the sweep, are now not run until S11. SEC-R9 is a blocker requirement. Lib tests cover tabs (`session_never_saves_an_ssh_tab_as_a_local_tab`), but nothing else covers this end to end with the fence armed.
- `remote_guard_home_overlap_sweep` is parked whole as S10a3. Two of its four steps are explorer commands (S10a3). The other two are S10a2's own deliverable: "save a server file in .config/vr-ide" (:1809) and "save as into .local/state/vr-ide" (:1838). These are the only harness proof that a server save onto this machine's config path writes nothing local and does not reload the config.
- Scenario: a regression in `snapshot`/`kept_terminals`/`restore::capture`, or in `config_kind` for a save, ships on team/ssh-ws with the guard suite green.
- Fix: split each test. Keep the passing safety asserts and the two save steps active in S10a2. Park only the `[remote]`/recent-row asserts (S11) and the two explorer steps (S10a3). D162 names stay as they are.

### [major] ai/away.rs:760-765 (`flush`) with :535 and :1026 — the away toggle made in an SSH-only window is dropped, then replaced by the file
- `state_path` is `None` while `!uses_local_state`, and `flush` then clears `owed_toggle`/`owed_denied`. The toggle stays only in `away.on`. As soon as a LOCAL session exists, `tick` loads the file (`synced_at` is still `None`). `load` no longer sees an owed toggle, so the file's value replaces the user's.
- Scenario:
  1. A window holds an SSH place and no LOCAL session (`ai.away` runs there; the harness hit it).
  2. The user turns away mode on.
  3. They start a local claude session.
  4. `<state>/ai-away` says off from an earlier toggle, so away mode turns off with no user action, and prompts are no longer handled while away.
  5. If the file is missing, the window stays on but the toggle is never written, so other windows never learn it.
- This breaks USER-13: code drops the user's decision.
- Fix: when `state_dir` is set and only `uses_local_state` is false, keep `owed_toggle`/`owed_denied`. `load` already lets an owed toggle win, and the first `flush` after a LOCAL session appears writes it.
- Test: SSH-only window → toggle on, file says off → add a LOCAL session → tick → `away.on` and the file both say on.

### [minor] commands/app.rs:88-103 and remote_file_tests.rs:1270 — Save All on quit with a pending server save never finishes the quit
- The fix correctly saves the tabs after a pending one (red proven). But once the server save lands, the window stays open, and the user has to quit again.
- The deleted `remote_lifecycle_quit_asks_once_and_save_all_waits_for_the_server_save` checked that the window quits after the server save. `remote_file_quit_save_all_with_a_slow_save_stays_open_and_modified:1270` now asserts `!app.quit` after heal, which locks in the opposite behaviour.
- USER-13: code can finish the quit itself. `leave_when_saved` already does this when `remote_ui.leaving = Some(Leave::Quit)` is set on `Pending`.
- Fix: set that on `Pending`, or drop the :1270 assert and add the quit-after-save case to S10b's acceptance explicitly.

### [minor] places.rs:395-428 (`ensure_place_watches`) — open tabs of a place are not watched again after it goes offline and comes back
- A place that leaves `Live` loses `watch`. When it is live again, only section folders are re-watched (`sync_section_watches`). The removed `ensure_place_watcher` also re-watched open documents (R23).
- This only matters once S10b or S11 can bring a place back to `Live` (today only `add_ssh` creates `Live`).
- Fix: carry a note to S10b/S11 — re-watch that place's open tabs (`watch(path)`, `set_own_writes`) when its watches start.

### [minor] remote/lifecycle.rs:658-672 — `remote.disconnect` and Close on an SSH section say "this window is not connected to an SSH host" while places are live
- `rleave.not_remote` is now wrong text in a reachable state.
- Fix: use a neutral "closing an SSH workspace is not available yet" notice until S10b, or note it in S10b's acceptance.

### [minor] Stale text and dead shims
- `cleanup/mod.rs:448` still says "a remote window has none here".
- `commands/explorer.rs:284` still documents `fs` as "(remote window)".
- `app_workspace.rs` keeps `server_safe`/`server_safe_err` as identity functions (the notes call them a cleanup candidate): inline them and delete.

## Adversarial checks with no finding
1. **Local reach without `is_remote`:**
   - Terminals: `add_tab`/`restart`/`line_place` go by place, and `add_tab_in` is session restore (LOCAL). `spawn_sized` callers are local shells, the `/ssh` ssh launch, and `login_tab` (accounts rows are never built for a remote picker).
   - Git: `App.git` is LOCAL only, `sync_places` binds every place.
   - Search: `open_result` opens locally only for `place.is_local()`, and `scope_place` follows the folder scope or the active place.
   - Watcher: separate receiver per place; `apply_place_event` touches only that place's section, git and tabs.
   - `start_program` refuses non-LOCAL (red proven). `plugin_tick`/away are gated by `uses_local_state` (red proven). `limits::check` and `auto_clear` skip SSH sessions per session; `prune` only deletes files of local runs.
   - Config: `config_kind` returns `None` for non-LOCAL (red proven). `config_file_changed` is reached only from LOCAL saves and the local watcher.
   - Session: tabs filtered by `view.place`, terminals and AI by `TermTab::is_remote`.
   - Recent: `remember_recent` is reached only via LOCAL `open_path`/`add_doc`.
   - Save As: the `/save-as` place comes from `typed_place`; a local stat happens only for LOCAL.
   - Pickers: `PickFor::{AddFolder, OpenServerFolder, AiAddFolder}` carry the place. `add_server_root` and `finish_server_add` do no local I/O (`Workspace::add_checked` is pure), and texts are sanitized. Late answers route by `WsJob.server`/`PendingAdd.place`, and place ids are never reused.
2. **Deleted cases:** each one I checked is old-window-only or has a per-place port. The two exceptions are the parked asserts above and the quit-after-save case.
3. **Parked tests:** the 12 lib cases are all explorer-file-command or go-to-file (S10a3). The 3 guard tests are mis-scoped in part (major 1).
4. **The two fixes:**
   - Save All: correct, red proven. The test answers both dialogs and checks local before server.
   - Search: `needs_folder_at(scope_place)` is correct, with red evidence (repro1) and the hit cases green.
5. **Harness on sections:** `add_server_place` + active place, fence armed. The red proof (`place_allows` → LOCAL: 66 missing refusals, 8 fence hits) against a green baseline is sound.
6. **Other rules:**
   - B5: a window with no SSH places behaves as before (`uses_local_state` is true, the `drain_fs_events` early return holds, the zip filters are no-ops).
   - i18n: en and vi match (one key replaced, 13 removed in both).

## Rule check S10a2
| ID | Result | Evidence |
|---|---|---|
| SEC-S1 | pass | place-typed fs, `config_kind`, `open_path`/`recheck` LOCAL-only; sweeps green, red2 fence hits |
| SEC-S2 | pass | `open_result`, `tab_of`, `retarget` LOCAL-only, `roots_changed` by wait place |
| SEC-S3 | pass | sweeps green; red2 66 missing refusals |
| SEC-S8 | pass | `segment`/prompts use validated `s.target`; snapshots |
| SEC-R8 | pass | per-place guards above; red1 config/start_program |
| SEC-R9 | fail (coverage) | code correct (session.rs:1116, kept_terminals, capture), active harness proof parked → major 1 |
| SEC-R19 | pass | `uses_local_state`, red plugin/away; no env path changed |
| SEC-R20/R24 | n-o | unchanged since S10a (`end_places`) |
| B5 | pass | see 6 |
| USER-13 | fail | major 2 (toggle dropped), minor 3 (user must quit again) |
| D151 | pass | scope delivered; S10a3/S10b items left as planned |
| D159 / D160 / D162 | pass | 12 + 3 ignores tagged; predicate as worded (D162 split → major 1) |
| i18n en/vi | pass | parity |

## Files read
Production diff read: ai/{mod, away, auto_clear, board_tab, limits, picker, plugin_installs, restore, roots, team_start}.rs, app.rs, app_workspace.rs, cleanup/mod.rs, commands/{app, completion, dialog, explorer, explorer_menu, file, find, remote, search, slash, team, terminal, workspace}.rs, config_reload.rs, folder_picker.rs, git.rs, i18n/{en,vi}.toml, orch/runtime.rs, place_jobs.rs, places.rs, remote/{lifecycle, mod}.rs, session.rs, ui/{ai_view, search_panel, welcome, welcome_accounts}.rs, tests/remote_guard.rs (harness + parked tests). place.rs: read (deletions). Tests: remote_file_tests (save-all cases), ignore tags by grep. Other test files and snapshots: skipped, since the notes, the per-ID table and the deleted-case table cover them.

## Round 2 — fix round 1 (8a5ec6d, diffed against 6adbb80)

**Verdict: APPROVED.** Both majors and all four minors are closed. One new nit (below) does not block.

| Round-1 finding | Status | Evidence |
|---|---|---|
| M1: guard tests parked too widely | closed | `remote_guard_home_overlap_sweep` is active again: save in .config, Save As into .local/state, every command, every slash command, and the asserts that the local decoy and copied.txt stay unchanged. Only new-file/delete is parked, in `remote_guard_home_overlap_explorer_commands` (S10a3). `remote_guard_session_keeps_the_server_folder_out_of_roots` is active through `session_case(false)`: roots, tabs, expanded, terminal and AI stay empty, the folder count is `usize::from(remote.is_some())`, the recent stores are clean, and the restart opens nothing. Only the `[remote]` and recent-row asserts are parked, in `..._saves_the_server_folder_in_remote` (S11). Red proofs: a session.rs mutation fails the guard test (guard_red.log), and a save-routing mutation fails the home sweep (guard_red2.log). The sweeps and the rest of the guard suite are green. |
| M2: away toggle dropped | closed | `flush` clears the owed values only when there is no `state_dir`. While the window is SSH-only it keeps them, and `load` lets an owed toggle win. `tick` flushes before it loads, so the first pass with a LOCAL session writes the toggle. `remote_ai_away_toggle_in_an_ssh_only_window_survives_until_a_local_session` covers it: the file says off, no write happens before the LOCAL session, the toggle is still on after it, and the file then says on. Red first (away_red.log). D160 still holds: `..._writes_no_state_file_without_a_local_session` stays green. |
| m3: quit after Save All | closed | On `Pending`, `answer_quit` sets `remote_ui.leaving = Some(Leave::Quit)`. `leave_when_saved` quits only when no save is pending and no tab is modified; otherwise it says `rleave.not_saved`. Tests: slow link (quits once the save lands, server text checked), live link (quits after the save), failed save (target is a directory: the window stays open and the tab stays modified). |
| m4: open tabs not re-watched after reconnect | carried | Recorded in the notes' "Carry-over for S10b / S11" with the exact re-watch steps. Not reachable today. |
| m5: misleading disconnect notice | closed | `remote.disconnect` names the active SSH place, or every SSH place when LOCAL is active, with the new `rleave.close_later`; it says `not_remote` only when the window has no SSH place. `close_place_asking` names its own place. en and vi strings match and read correctly. The test covers both languages, checks the place stays live, and checks that a LOCAL-only window still says `not_remote`. `retry_place` on a place that is not live still says `not_remote`; that is left for S10b (a dropped place). |
| m6: stale text and dead shims | closed, with one nit | `server_safe`/`server_safe_err` are deleted and inlined. Every former call site (`finish_add`, the nested-folder question, `ws.replaced`, `finish_open`) handles LOCAL folders only; server text goes through `finish_server_add`, which sanitizes. The cleanup doc is fixed. |

### New (minor, non-blocking)
- [minor] commands/explorer.rs:284 — the new doc comment for `Explorer.fs` links to `[App::fs]`, a method S10a2 deleted. It should name `App::local_fs`. Only rustdoc's broken-link lint would catch it; there is no behaviour change. Fix it in S10a3, or now as a one-line edit.

### Rule check S10a2 (round 2)
| ID | Result | Evidence |
|---|---|---|
| SEC-R9 | pass | the session guard is active (red: session.rs mutation); the S11 half is parked |
| SEC-R8 / SEC-S1 | pass | home-overlap save steps active (red: save-routing mutation); sweeps green |
| USER-13 | pass | away toggle kept; Save All finishes the quit by itself |
| D160 / D162 | pass | no state file is written without a LOCAL session; ignores narrowed to the S10a3 explorer steps and the S11 rows |
| i18n en/vi | pass | `rleave.close_later` in both; parity tests green per lib.log (2612 passed, 0 failed) |

### Files read (round 2)
ai/away.rs, commands/app.rs, remote/lifecycle.rs, i18n/{en,vi}.toml, app_workspace.rs, cleanup/mod.rs, commands/explorer.rs, remote_ai_tests.rs, remote_file_tests.rs, remote_lifecycle_tests.rs, tests/remote_guard.rs: read. explorer_tests.rs (6 lines, a notice text): skipped, covered by the notes.
