# Review S10a3 — explorer file commands per place

Verdict: **APPROVED** (code: no blocker/major; security: SECURE — no reachable path sends a section row's operation to LOCAL disk or to another server).

Scope: `git -C .claude/worktrees/s10a3 diff 3d24fe4..494802f` (commits f9a9647, 494802f).

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/commands/explorer.rs | read (whole hunk set, plus `host`, `paste` head, `target_dir`, `targets`, `targets_place`, `copy_free`, `move_and_finish` body, `reload_all`) |
| crates/vr-ide/src/commands/dialog.rs | read |
| crates/vr-ide/src/commands/explorer_menu.rs | read |
| crates/vr-ide/src/commands/palette.rs | read |
| crates/vr-ide/src/commands/search.rs | read (+ `open_folder_at`/`open_scope` callee) |
| crates/vr-ide/src/commands/slash.rs | read |
| crates/vr-ide/src/commands/terminal.rs | read (+ `commands/ssh.rs active_base` callee) |
| crates/vr-ide/src/ai/mod.rs, ai/remote.rs | read |
| crates/vr-ide/src/app.rs, app_workspace.rs | read |
| crates/vr-ide/src/place.rs, place_jobs.rs, place_table.rs | read (+ `places.rs` `reserve_id`/`insert`/`remove`/`fs` callees) |
| crates/vr-ide/src/i18n/en.toml, vi.toml | read |
| crates/vr-ide/tests/remote_guard.rs | read (only the two ignore removals + doc comments changed) |
| crates/vr-ide/src/*_tests.rs (context_keys, explorer_menu, explorer, place, remote_explorer, remote_file, slash) | skimmed via notes and targeted run; assertions not re-audited line by line |

## What was checked (focus of the brief)
- Place captured late: every dialog carries the place of the row it started on (`DialogAction::{NewKind,NewEntry,Rename,MoveTo,Trash}` with `PlaceId`); `dialog.rs` dispatches only the `_at` forms. The path-only `answer_new/answer_move/answer_trash/rename_in` have no production caller (tests only).
- Dialog confirmed after disconnect/removal: every `_at` answer re-resolves `op_fs(app, place)` → `places.fs(place)`, `None` when not live; refused with a notice, nothing read or written. `OpFs::Place` only takes `At`s of its own place, so even a job queued in `run_paths` and run after a disconnect can only fail on the old connection, never fall back to local. Place ids are never reused (`Places::reserve_id`, removed ids retired), so a stale id cannot address another server.
- LOCAL/remote choice: `op_fs` decides by `place.is_local()` only; `host(app, place)` is `Some` for every non-local place, so `app.trash.trash` (local trash) is reachable only for LOCAL. Local stats (`symlink_metadata`, `canonicalize`) are all behind `place.is_local()`.
- Path escape: names go through `validate_name`; joins through `ensure_within` (lexical, normalizes `..`) against that place's root; server-side symlink resolution stays the helper's (SEC-R12, unchanged design).
- Cross-place: selection is single-place (`sel_place`), paste refuses `copied_place != cursor_place` before any resolve; `tabs_under`, `check_tab_free`, `retarget`, `paths_moved`, `note_written_at`, `refresh_after` all filter by place.
- `open_tool` disconnected, `Picker::build_in`, `start_index` per place (server lists its own files), recovery names per place, PLAIN_SSH → Any (`active_base` uses LOCAL folders only): correct.

## Tests run by the reviewer
- `run-heavy.sh cargo test -p vr-ide --lib -- explorer place slash` → `438 passed; 2 failed; 3 ignored`. The 2 failures are `remote_ai_tests::remote_ai_starts_in_session_place` and `qc_s8a::remote_ai_qc_s8a_places_flow`, both failing in `assert_fake_claude` at remote_ai_tests.rs:603 (`left: Some("/usr/bin/codex")`): a codex binary on this machine's PATH, not this diff (known FL11 reds).
- `run-heavy.sh cargo test -p vr-ide --test remote_guard -- --exact remote_guard_explorer_actions_reach_the_server_only remote_guard_home_overlap_explorer_commands` → `2 passed; 0 failed` (36.75 s).
- `grep -rn 'ignore = "S10a3' crates/` → 0.

## Findings

[minor] crates/vr-ide/src/commands/explorer.rs:2073 and :2082 — New File outside the explorer does not refuse a disconnected place up front
Scenario: active tab is a file of `SSH: devbox`, the place drops, focus in the editor, ctrl+n → the name prompt opens; the user types a name, submits, and only then gets `place_offline` in the reopened dialog. Same for the no-cursor-row branch (`app.active_place()`). No I/O happens (op_fs refuses), but the brief's "refused with one notice before any I/O" is met only late; the explorer paths (`cursor_usable`) refuse at once.
Fix: after choosing `(place, dir)` call `if !usable(app, place, false) { return Ok(()) }` before `prompt_new_in`.

[minor] crates/vr-ide/src/commands/explorer.rs:2204 (also `rename_then`, `answer_move_at`) — a section removed while its dialog is open reports "no folder"
Scenario: Rename dialog open on a section row, user closes the section (x), submits → `within`/`below_root_of` find no tree and say `app.no_folder` instead of naming the place. Nothing is touched; only the message is misleading.
Fix: resolve `op_fs(app, place)` before `within` in `answer_new_at` / `rename_then` / `answer_move_at` (as `answer_trash_at` already does).

[minor] crates/vr-ide/src/commands/explorer.rs:1812, 2182, 2430, 2818, 3173 — path-only entry points kept with a LOCAL-first guess
Scenario: `place_of_path` returns the window's place for a path both LOCAL and a section hold; today only tests call `answer_new/answer_move/answer_trash/rename_in`, but a future caller would act on LOCAL for a server path (the class of bug this task removes; CLAUDE.md: code decides from known data, not a guess).
Fix: delete them (tests call the `_at` forms) or mark `#[cfg(test)]`.

## Rule check S10a3
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | diff = 24 files in the S10a3 row scope; no S11/S12 files |
| BASE-2 | pass | `DialogAction` carries place; `run_paths(place, ..)`; existing signatures kept beside `_at` forms |
| BASE-3 | pass | notes red1.log: 3 mutations (op_fs local, note_written_at local, /rename local) fail the named tests |
| BASE-4 | pass | real output quoted (related3, guard_s10a3, lib_full, guard2); reviewer rerun matches |
| BASE-6 | pass | comments English, explain why; stale "S10a3" history comments removed |
| BASE-9 | pass | ops confined by `within`/`below_root_of` per place; disconnected place refused in `op_fs`/`usable` before I/O |
| BASE-10 | pass | targeted filters + 2 guard tests; reviewer rerun green except unrelated env reds |
| BASE-16 | pass | reuses `PlaceFs`, `workspace_of`, `open_at_then`, `Picker::build_in`; `OpFs` is a thin adapter, no duplicated access logic |
| BASE-22 | pass | `_at` naming consistent with `open_at` |
| BASE-23 | pass | explorer command+dialog, Enter/click, `/rename`, save→note_written_at, guard full flow tested |
| BASE-25 | pass | guard2.log fmt+clippy clean |
| BASE-32 | pass | 0 `ignore = "S10a3`; D159 12 cases + D162 2 guard tests un-ignored and passing |
| BASE-46 | pass | guard2 + rerun2 after last edit |
| AC-R17 | pass | `remote_guard_explorer_actions_reach_the_server_only ... ok` (reviewer run) |
| SEC-S1 | pass | slash.rs `rename` uses the tab's place via `rename_in_at`; `same_path_decoys::rename_server_file...` in notes; code read |
| SEC-S2 | pass | `retarget`/`tabs_under`/`check_tab_free` filter `v.place == place`; LOCAL root change rebuilds only a LOCAL picker |
| USER-13 (code decides) | pass | place fixed by code from the row into the dialog; refusal by code. Minor 3 notes the leftover LOCAL-first guess (unused in production) |
