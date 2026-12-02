# Review S8a (code + security), commit 2d91496, team/s8a

Verdict: **APPROVED** (no blocker or major; 4 minor, three of them latent until S10a)

Tools used: Read, Bash (git diff/log/grep, sed, ls only). No build or test was run.

## Findings

1. [minor] crates/vr-ide/src/ai/mod.rs:1207 + i18n/en.toml:1158, vi.toml:1154: the "AI:" prefix shows twice.
   Scenario: `start_program` returns `ai_place.not_local`, and that text already starts with "AI: ". Every caller then prefixes it again: picker_enter / start_new_in / restart_in use `format!("AI: {e}")`, and switch::run uses "AI: switch to X failed: {e}". The user sees "AI: AI: a session of an SSH workspace ...". Only the defence-in-depth guard reaches this text (red proof (a) shows it).
   Fix: drop the leading "AI: " from `not_local` in both en and vi.

2. [minor, latent until S10a] crates/vr-ide/src/ai/remote.rs:187-194 with :282 (`open_tool`): `/ai <tool>` on a place that has no connection returns Ok without saying anything.
   Scenario: `open_tool` finds Unknown or Failed, sets `then`, and calls `ask`. `ask` records `Err("not connected")` but starts no slot. `poll` therefore never takes `then`: nothing starts, no notice is shown, and the stale `then` starts a session much later, when that place is asked again after it reconnects.
   Not reachable on master: the old window's place is created Live, and nothing on master moves it to Disconnected. S10a makes it reachable.
   Fix: in `open_tool`, when `ask` left no `asking` slot, clear `then` and return `act(app, place, name)` (it gives "lookup failed ... not connected").

3. [minor, latent until S10a] crates/vr-ide/src/ai/mod.rs:2260 `rebuild_picker` rebuilds with `Picker::build_for` (LOCAL) and drops `old.place`. It has the same defect as app_workspace.rs:612, which the notes already hand to S10a.
   Scenario: in S10a, if an SSH-place picker is rebuilt this way, the next Enter starts the session on this machine.
   Not reachable today: an SSH picker has no account rows, so neither the add-account path nor the remove-account path that calls `rebuild_picker` can run there.
   Fix: `Picker::build_in(app, old.place, …)`. Add this to the S10a carry list together with app_workspace.rs:612, `add_folder_picked`/`roots_changed`, and `PendingAdd` (it keeps no place; `start_new_in` starts on LOCAL).

4. [minor] crates/vr-ide/src/ai/spawn.rs:145: `Kind::without_plugin` now has no production caller (S8a removed the strip in `start_run`). Only ai_team_tests uses it, and its doc comment still says it is used "for a session that runs on a server".
   Fix: remove it and its test assertions, or mark it `#[cfg(test)]`.

## Points checked (no defect)
- Place decision (1): `new_place` is decided once per request, `Picker.place` is stored already mapped by `start_place`, and `picker_enter`, `open_second`, `add_folder`, `refresh_folder_step`, `ask_remove_picked` and `sync`/`rebuild` all read `p.place`. Focus moved after the picker opened does not change where the session starts. User text only picks the tool and account, never the place.
- Server sessions (2): `spawn_kind_in` hands every non-LOCAL place to `remote::spawn` before `account_hold`, `review::start` and `start_program`. `open_new_in` and `restart` skip `needs_check`. `roots::for_session` and `sync` are reached only from local starts, or only touch sessions that have `usage_files`. `switch::tick` skips SSH sessions, and `switch::run` → `start_program` refuses them. A local session cannot start on a server: `TermTab::new` defaults to LOCAL and `set_place` is called only in remote.rs.
- Per-place lookups (3): one `BTreeMap<PlaceId, Lookup>`, and `poll` takes in every place. The `noticed` set is per place. `active_place` reads the AI row from `session_place`, and the picker falls back to `last`.
- Removals (4): no reference to UNNAMED_SERVER, set_remote, MAX_ID or spawn_started is left. `reserve_id` uses `checked_add`. The notes say place_audit MARKED is unchanged, and the "guarded" marker was moved, not dropped.
- B5 (5): `start_place` maps LOCAL to `window_place()`. In the old window the picker, the folder, `folder_text` (same `Remote` handle through `places.ssh(window).live()`), `host` and the tab place all resolve to the window place. `become_local` is refused while sessions exist, so the window place id stays stable.
- spawn_session (6): it is `#[cfg(test)]`. Every production start goes through `spawn_kind_in`: restore and team_start through `spawn_kind`, which passes LOCAL.
- i18n (7): the en and vi blocks match. Only finding 1 applies.
- Red proofs (8): the .orig copies are in qa-artifacts/S8a, and the mutations line up with the asserting lines. The `|| true` / `&& false` grep finds nothing. The worktree is clean.

## Rule check S8a
| ID | Status | Evidence |
|---|---|---|
| USER-13 | pass | Code fixes the place: new_place → Picker.place → session_place. No choice is left to the model or the user. |
| D125 | pass | The tests use tempdir state and HOME. The reviewer read no store either. |
| D131 / AC-T11 | pass | The remote dispatch runs before any grant, snapshot or account step. `start_program` refuses a non-LOCAL place. |
| B5 | pass | `start_place` maps LOCAL to the window place, and the old-window tests are kept. |
| SEC-S1 | pass | Place comes from tab or picker, never from `is_remote()`, on the S8a paths. |
| SEC-S2 | pass | Lookups and open counts are keyed by PlaceId. The latent path-equality rebuild (app_workspace.rs:612) is carried to S10a. |
| SEC-S3 | pass | Accounts are refused on an SSH place, and `tick` skips SSH sessions. |
| SEC-S4 | n-o | S10b |
| SEC-S5 | n-o | restore is unchanged; capture filters remote tabs. |
| SEC-S6 | pass | `start_at` / `server_root` use only that place's folders, and `local_tab_dir` uses only `Root::local`. |
| SEC-S7 | n-o | S10a/b |
| SEC-S8 | pass | `host` uses the validated target or the sanitized host. `folder_text` is sanitized. |
| SEC-S9 | n-o | merge gate |

## Files read
- crates/vr-ide/src/ai/mod.rs: read
- crates/vr-ide/src/ai/picker.rs: read
- crates/vr-ide/src/ai/remote.rs: read
- crates/vr-ide/src/ai/switch.rs: read
- crates/vr-ide/src/commands/terminal.rs: read
- crates/vr-ide/src/i18n/en.toml: read
- crates/vr-ide/src/i18n/vi.toml: read
- crates/vr-ide/src/places.rs: read
- crates/vr-ide/src/ui/ai_view.rs: read
- crates/vr-ide/src/remote_ai_tests.rs: read (S8a block and the fixture changes)
- crates/vr-ide/src/place_tests.rs, ai_away_tests.rs, reload_tests.rs: skipped in detail. Their only change is set_remote → set_place in the call sites, confirmed by grep.
