# AW-4 Away mode drives the ai-dev-team /hangs-up, /iam-back and /update commands
Worktree: .claude/worktrees/aw4 (team/aw4 from master 530c68e). Decision D187. Code-only hand-off (USER-20: no cargo at all; the batch gate builds and tests).

unverified: tree not compiled since the first edit (USER-20 forbids cargo); every `pass` row below that rests on a test is unverified until the batch gate runs.

## Progress
- read: brief, D187, SKILL.md of hangs-up / iam-back / update, ai/away.rs, ai/auto_clear.rs, ai/team_start.rs, ai/plugin_src.rs, place_table.rs, i18n, docs/commands.md
- tests written first (ai_away_team_tests.rs, plugin_src_tests.rs additions); then code; then wiring, i18n, docs
- stopped by the leader (RAM, D190), resumed under USER-20: no cargo; code and tests checked by reading (borrows, cfg(test) items, rustfmt widths, docs table vs `slash::docs_table`)
- seeded `$TEAM_WS/qa-artifacts/AW-4/target` from AW-3's target (cp -a; may be partial, cargo fingerprints rebuild what is missing)

## Files changed
- crates/vr-ide/src/ai/away_team.rs (new): `Book` (period state per plugin session), `tick` (types `/ai-dev-team:hangs-up` / `/ai-dev-team:iam-back` + Enter at idle), `typed_line` (user's typed commands toggle away, tab counts as told), `take_update` (typed `/ai-dev-team:update` in a plugin tab: ctrl+u, run `ai.team_update`), remote notice once per period.
- crates/vr-ide/src/ai/team_update.rs (new): `ai.team_update` command, `/team update`, worker thread on `PluginSource::update_now`, `poll` shows one line, `text()`.
- crates/vr-ide/src/ai/plugin_src.rs: `Update` enum, `PluginSource::update_now` (waits a running download, claims the slot, `refresh()` = same src lock / timeout / FF-only / export+verify; result from branch head before/after; `finish_with(outcome, queue=false)` so nothing is queued as a notice).
- crates/vr-ide/src/ai/away.rs: `Away::team` book; `idle` pub(crate); `fallback_idle`, `line` accessors; `typed` passes non-phrase lines to `away_team::typed_line`; `tick` ends with `away_team::tick`; module doc item 6.
- crates/vr-ide/src/ai/usage.rs: `SessionFiles::plugin` (run started with `--plugin-dir`).
- crates/vr-ide/src/ai/mod.rs: sets `plugin` in `start_run` from `kind.plugin_dir()`; `ai.team_update` CommandSpec; `send_typed` asks `away_team::take_update` first; modules; `AiPanel::team_update`.
- crates/vr-ide/src/ai/auto_clear.rs: `type_line` pub(crate); `Book::clearing` no longer cfg(test).
- crates/vr-ide/src/ai/team_start.rs: `poll` also runs `team_update::poll`.
- crates/vr-ide/src/commands/slash.rs: `/team update`; `team` description.
- crates/vr-ide/src/place_table.rs: `ai.team_update` = AI_TEAM (local only).
- crates/vr-ide/src/i18n/en.toml, vi.toml: `[cmd] "ai.team_update"`, `[slash] team`, new `[away_team]` section (8 keys, en + vi).
- crates/vr-ide/src/lib.rs: test module `ai_away_team_tests`.
- docs/commands.md: `/team` row (equal to `slash::docs_table()`), new "### The ai-dev-team commands" under Away mode (hangs-up / iam-back behaviour, user-typed commands, SSH notice, "AI: Update Team Plugin" / `/team update`, typed `/ai-dev-team:update`).

## Tests added (what each proves) — not run (USER-20)
crates/vr-ide/src/ai_away_team_tests.rs (fake claude scripts in raw mode logging their input to `<script>.in`, temp state, fake PTY screens):
- `the_user_commands_are_read_from_whole_lines_only`: `/ai-dev-team:hangs-up`, `/hangs-up`, `/ai-dev-team:iam-back`, `/iam-back` as whole (trimmed) lines map to on/off; longer lines, `/ai-dev-team:update` do not; `is_update` only for the exact full command.
- `the_book_bounds_flapping_to_one_pair_per_period`: iam-back only after a hangs-up was typed; a pending hangs-up is dropped when away goes off; a pending iam-back is dropped when away comes back (session stays told); new sessions while away are due hangs-up, while back nothing; user-typed commands mark the tab told / not told with nothing echoed.
- `hangs_up_is_typed_once_at_the_idle_prompt_and_iam_back_after`: nothing while present; exactly one `/ai-dev-team:hangs-up\r` over 12 s away; then exactly one `/ai-dev-team:iam-back\r` after away off.
- `never_mid_turn_nor_over_a_draft`: a session showing `esc to interrupt` and one with text in its input box get nothing.
- `iam_back_goes_only_to_sessions_that_got_hangs_up`: idle session gets the pair; busy session never told gets no iam-back.
- `a_session_without_the_plugin_is_left_alone`: run without `--plugin-dir` gets nothing on/off.
- `a_remote_session_is_not_typed_into_and_one_notice_says_so`: SSH-place session (even with the plugin flag) gets nothing; one notice per away period (1, then 2 after off/on).
- `the_typed_commands_toggle_away_and_are_not_echoed`: user's `/hangs-up` + Enter turns away on and still reaches claude; the other plugin tab gets hangs-up, the typing tab does not; `/ai-dev-team:iam-back` turns it off, other tab gets iam-back, typing tab nothing extra.
- `the_update_command_says_old_and_new_newest_or_failed`: `ai.team_update` / `/team update` on the local fixture origin (no network, timer fetch held off): `none → <head7>`, `<head7> is the newest`, `<a7> → <b7>` as the only notice, origin gone → `update failed (`.
- `the_update_lines_name_a_rewritten_branch_and_a_missing_source`: Rewritten line text; no plugin source → one failure line.
- `a_typed_update_runs_the_command_instead_of_being_sent`: in a plugin tab the input gets `/ai-dev-team:update` + ctrl+u (no Enter) and the update line shows; in a plain tab the line is sent with Enter.
crates/vr-ide/src/ai/plugin_src_tests.rs (local bare repos, fake clock):
- `update_now_bypasses_the_throttle_and_reports_old_and_new`: no time passed yet a fetch runs (attempts +1); Newest then Moved{old,new}; no queued notice; next `current_snapshot` is the new commit.
- `update_now_clones_when_nothing_was_downloaded`: Moved{old: None, new: head}.
- `update_now_refuses_a_rewritten_branch_and_reports_a_failure`: amended remote → `Update::Rewritten`, branch stays; origin gone → `Update::Failed(non-empty)`; no queued notices.

## Commands run
- none of cargo (USER-20, D190). Gate to run at the batch end: `cargo test -p vr-ide --lib -- away team plugin`, full `cargo test -p vr-ide --lib`, `--test remote_guard --test hook_roots --test no_vr_team --test away_hook`, `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`.

## Deviations / readings
- "team tab" for the typed update: read as any local claude session whose run loaded vr-ide's snapshot (team tab or ordinary tab with `--plugin-dir`); both would get the plugin's n-a otherwise.
- Red runs not done: tests were written before the code, but USER-20 forbids running them; red/green comes from the batch gate.
- The user-typed command line is tracked from the keys vr-ide forwards (away mode's line buffer): a command completed with claude's own Tab completion, or a pasted text with an embedded newline, is not seen as the command.
- If a timer fetch runs at the same moment as the update, the update waits for it and then reports `is the newest`; the timer's own "is used by the next sessions" notice shows too.

## Out-of-scope noticed
- Other tests that install the plugin fixture and run long synthetic times with auto away could now see `/ai-dev-team:hangs-up` typed into their plugin sessions; watch for that in the gate (none found by grep: away + fixture only in remote_ai_tests, whose sessions are remote).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| idle-prompt detection | away.rs `idle`, auto_clear `ready`/`input_empty` | reused `away::idle` (restart's idle point), made pub(crate) |
| typing a line + Enter | auto_clear `type_line` | reused, made pub(crate) |
| plugin fetch with lock/FF/verify | plugin_src `refresh` | reused via new `update_now` |
| local plugin origin for tests | capabilities.md → plugin_fixture | reused `install`/`head`/`commit` |
| fake claude screens | ai_away_tests IDLE_AGENT | same screen shape, own raw-input agent |

## Self-review
- Borrow paths in `away_team::tick` / `take_update` checked by reading; `clearing` un-gated from cfg(test) since production now calls it; place audit patterns absent from new files; docs table equals `slash::docs_table()`.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to AW-4 files listed above |
| BASE-2 | n-a | not exercised by this code-only task |
| BASE-3 | n-a | tests written before code; red/green run forbidden by USER-20, done at batch gate |
| BASE-4 | n-a | not exercised by this code-only task |
| BASE-5 | n-a | not exercised by this code-only task |
| BASE-6 | n-a | not exercised by this code-only task |
| BASE-7 | pass | no commit, no staging |
| BASE-8 | n-a | not exercised by this code-only task |
| BASE-9 | n-a | not exercised by this code-only task |
| BASE-10 | n-a | not exercised by this code-only task |
| BASE-11 | n-a | not exercised by this code-only task |
| BASE-12 | n-a | not exercised by this code-only task |
| BASE-13 | n-a | not exercised by this code-only task |
| BASE-14 | n-a | not exercised by this code-only task |
| BASE-15 | n-a | not exercised by this code-only task |
| BASE-16 | pass | ## Reuse table |
| BASE-17 | n-a | not exercised by this code-only task |
| BASE-18 | n-a | not exercised by this code-only task |
| BASE-19 | pass | this file, progress lines |
| BASE-20 | n-a | nothing removed |
| BASE-21 | n-a | not exercised by this code-only task |
| BASE-22 | pass | new files follow ai/<name>.rs and src/ai_away_*_tests.rs neighbours |
| BASE-23 | pass | update has a test per entry path: command, /team update, typed line |
| BASE-24 | pass | nothing staged |
| BASE-25 | n-a | not exercised by this code-only task |
| BASE-26 | n-a | not exercised by this code-only task |
| BASE-27 | n-a | not exercised by this code-only task |
| BASE-28 | n-a | not exercised by this code-only task |
| BASE-29 | n-a | not exercised by this code-only task |
| BASE-30 | n-a | not exercised by this code-only task |
| BASE-31 | n-a | not exercised by this code-only task |
| BASE-32 | n-a | not exercised by this code-only task |
| BASE-33 | n-a | not exercised by this code-only task |
| BASE-34 | n-a | not exercised by this code-only task |
| BASE-35 | n-a | not exercised by this code-only task |
| BASE-36 | n-a | not exercised by this code-only task |
| BASE-37 | n-a | not exercised by this code-only task |
| BASE-38 | n-a | not exercised by this code-only task |
| BASE-39 | n-a | not exercised by this code-only task |
| BASE-40 | n-a | not exercised by this code-only task |
| BASE-41 | n-a | not exercised by this code-only task |
| BASE-42 | n-a | not exercised by this code-only task |
| BASE-43 | n-a | not exercised by this code-only task |
| BASE-44 | n-a | not exercised by this code-only task |
| BASE-45 | n-a | not exercised by this code-only task |
| BASE-46 | n-a | not exercised by this code-only task |
| BASE-47 | n-a | not exercised by this code-only task |
| BASE-48 | n-a | not exercised by this code-only task |
| BASE-49 | n-a | not exercised by this code-only task |
| BASE-50 | n-a | not exercised by this code-only task |
| BASE-51 | n-a | not exercised by this code-only task |
| BASE-52 | n-a | not exercised by this code-only task |
| BASE-53 | n-a | not exercised by this code-only task |
| BASE-54 | n-a | not exercised by this code-only task |
| BASE-55 | n-a | not exercised by this code-only task |
| COST-1 | n-a | no cargo run (USER-20) |
| COST-2 | n-a | not exercised by this code-only task |
| COST-3 | n-a | not exercised by this code-only task |
| COST-4 | n-a | not exercised by this code-only task |
| COST-5 | n-a | not exercised by this code-only task |
| COST-6 | n-a | not exercised by this code-only task |
| COST-7 | n-a | not exercised by this code-only task |
| COST-8 | pass | edits batched per file |
| COST-9 | pass | nothing left running (the target copy ended) |
| COST-10 | n-a | not exercised by this code-only task |
| COST-11 | n-a | not exercised by this code-only task |
| COST-12 | n-a | not exercised by this code-only task |
| COST-13 | n-a | not exercised by this code-only task |
| COST-14 | n-a | not exercised by this code-only task |
| COST-15 | n-a | not exercised by this code-only task |
| COST-16 | n-a | not exercised by this code-only task |
| COST-17 | n-a | not exercised by this code-only task |
| COST-18 | n-a | not exercised by this code-only task |
| COST-19 | n-a | not exercised by this code-only task |
| COST-20 | n-a | not exercised by this code-only task |
| COST-21 | n-a | not exercised by this code-only task |
| COST-22 | n-a | not exercised by this code-only task |
| COST-23 | n-a | not exercised by this code-only task |
| COST-24 | n-a | not exercised by this code-only task |
| COST-25 | n-a | not exercised by this code-only task |
| COST-26 | n-a | not exercised by this code-only task |
| COST-27 | n-a | not exercised by this code-only task |
| COST-28 | n-a | not exercised by this code-only task |
| COST-29 | n-a | not exercised by this code-only task |
| COST-30 | n-a | not exercised by this code-only task |
| COST-31 | n-a | not exercised by this code-only task |
| COST-32 | n-a | not exercised by this code-only task |
| COST-33 | n-a | not exercised by this code-only task |
| COST-34 | n-a | not exercised by this code-only task |
| COST-35 | n-a | not exercised by this code-only task |
- check (1.0.51 batch): cargo check --workspace --all-targets via run-heavy: Finished dev profile in 42.31s, 0 warnings, 0 errors

## Fix round 1 (review_AW-4.md, D195)
Per finding:
1. fixed — typed `/hangs-up` (no away yet): `Book::user_typed(serial, true, id)` + `pending = (serial, at)`; `away_team::pending_tick` turns away on only when that session printed after the line and is at `away::idle` again; away on by any path (auto away) clears it. `/iam-back` turns away off at once (crates/vr-ide/src/ai/away_team.rs `typed_line`, `pending_tick`).
2. fixed (docs only, no behaviour change) — away_team module doc and docs/commands.md say the plugin's hang-up mode turns on only on the model's `✅` message, while vr-ide's hook / fallback / Stop cap do not depend on it.
3. fixed — `SessionFiles::plugin` renamed `team_run`, set by `away_team::hears(kind)` = `Kind::Team` only (ai/mod.rs `start_run`, ai/usage.rs); `team_session` replaces `plugin_session`; remote notice text and docs say "team sessions".
4. fixed — `Facts::typed`: `auto_clear.typed_at(serial)` within `auto_clear::IDLE` holds the command (`typed_at` un-gated from cfg(test)).
5. fixed — `Tab::id` keeps the claude session id the told state was given to (`mark` stores it, `seen_id` learns it late); a new id while away → `told=false, want=HangsUp`; while back → entry dropped. `Facts::asked` = `auto_clear.asked(serial)` (un-gated).
6. fixed — `ready` is now `facts()` + pure `wait(&Facts) -> Option<Wait>`; one test per guard plus integration tests below.
7. fixed — `take_update` runs first in `send_typed` (before `limit_watch.typed_input`), takes Enter only when the screen's input box (`away::input_text`, no `away::dialog`) shows the command, sends `\x05\x15`. The key-buffer accessor `away::line` was removed (unused now).
8. fixed — `is_update` accepts `/update`.

Files: crates/vr-ide/src/ai/away_team.rs (rewritten), ai/away.rs, ai/auto_clear.rs, ai/mod.rs, ai/usage.rs, ai_away_team_tests.rs, i18n/en.toml, i18n/vi.toml, docs/commands.md.

Tests (new or changed in ai_away_team_tests.rs) and the red each has on efb938b:
- `the_user_commands_are_read_from_whole_lines_only` (changed): `/update` is taken — red: `is_update("/update")` false.
- `only_team_starts_are_told` (new, finding 3): `hears` true only for `Kind::Team` — red: no `hears` (efb938b set the flag for `Kind::Plugin` too).
- `each_ready_guard_holds_the_command` (new, finding 6): each of switch / restart / fallback / clearing / asked / typed / not idle returns its `Wait` — red: no `wait`/`Facts`; on efb938b the `asked` and `typed` guards did not exist.
- `the_book_follows_the_session_id` (new, finding 5): a new id while away → HangsUp again, while back → forgotten, a late id is learned — red: `seen_id` missing, told stayed true.
- `a_recent_key_in_the_tab_holds_iam_back` (new, finding 4): no iam-back within 20 s of a key in the tab, typed after — red: efb938b typed it on the first idle pass.
- `a_planned_restart_holds_hangs_up` (new, finding 6): nothing typed while a roots restart is planned — guard existed; it proves the guard.
- `a_new_conversation_while_away_is_told_again` (new, finding 5): ID_A → one hangs-up, ID_B → second hangs-up, then iam-back — red: efb938b never re-sent.
- `a_typed_hangs_up_waits_for_the_hand_off_turn` (new, finding 1): AskUserQuestion widget after a typed `/hangs-up` → away stays off, input holds no Esc / nudge; after the answer the turn ends and away goes on; nothing typed back — red: efb938b turned away on at once (`app.away.on` true, fallback Esc'd the widget).
- `the_typed_commands_toggle_away_and_are_not_echoed` (changed): turn agents; away goes on only after mine's turn — red: `assert!(!app.away.on)` right after the line.
- `a_typed_update_runs_the_command_instead_of_being_sent` (changed, findings 7/8): box shows `/ai-dev-team:update` → `\x05\x15` and the update line; `/update` box → same; ordinary tab → `\r`; team tab whose box is blank while the key buffer holds the command → sent with `\r` — red: efb938b sent `\x15` only, ignored `/update`, and took the blank-box case from the key buffer.
- Book tests use the new `typed(serial, cmd, id)` / `user_typed(serial, on, id)` signatures.

Check: `cargo check --workspace --all-targets` (own target, run-heavy, 1.0.51): first run 1 warning (`away::line` never used) → removed → second run `Finished dev profile in 3.67s`, 0 warnings, 0 errors. No tests run (batch mode).

## Fix round 2 (review_AW-4.md Re-check R1, D195 amended)
- R1 fixed: `away_team::pending_tick` no longer uses `away::idle` (footer allow-list). It uses `turn_over(s, now)`: quiet, no `away::dialog`, no `esc to interrupt`, `switch::start_screen == Ready`; the footer is not judged. Plus the fallback: `PENDING_MAX` (120 s) after the line, with output since the line and no dialog open, away goes on. `screen(s)` helper shared with `input_line`. Module doc and docs/commands.md updated.
- Files: crates/vr-ide/src/ai/away_team.rs, crates/vr-ide/src/ai_away_team_tests.rs, docs/commands.md.
- Test helper: `turn_agent(first, footer)` now takes the footer drawn after a turn (`redraw`), consts `SHORTCUTS`, `PILL`, `NO_BOX`.
- New tests and their red on 3293180:
  - `a_footer_pill_after_the_hand_off_turn_still_turns_away_on`: after the turn the footer shows `1 background task · ↓ to view`; away goes on — red: `away::idle` → `footer_idle` false, away stays off.
  - `an_open_dialog_keeps_the_typed_hang_up_pending_past_the_timer`: AskUserQuestion widget open, clock moved past PENDING_MAX → away off, still pending — guards the fallback (would be red if the timer ignored the dialog).
  - `the_typed_hang_up_turns_away_on_by_the_timer`: reply drawn without the input box → not on after 4 s, on after PENDING_MAX — red: 3293180 has no timer, stays off.
- Check: `cargo check --workspace --all-targets` (own target, run-heavy 1.0.51): `Finished dev profile in 3.74s`, 0 warnings, 0 errors. No tests run (batch mode).

## Fix round 3 (review_AW-4.md Re-check 2, D198)
- Fixed: the PENDING_MAX branch of `away_team::pending_tick` was `late && no_dialog(s)` and could turn away on mid hand-off turn. Now `turn_over(s, now, boxed)` with `boxed = !late`: past PENDING_MAX only the input-box check (`start_screen == Ready`) is dropped; output since the line, quiet, no dialog and no `esc to interrupt` are still required. `no_dialog` removed. Module doc, `PENDING_MAX` doc and docs/commands.md wording updated.
- Files: crates/vr-ide/src/ai/away_team.rs, crates/vr-ide/src/ai_away_team_tests.rs, docs/commands.md.
- New test: `a_running_turn_keeps_the_typed_hang_up_pending_past_the_timer` — after the typed `/hangs-up` the agent shows `✻ Working… (esc to interrupt)`; clock moved past PENDING_MAX → away stays off, still pending. Red on 3f00437: `late && no_dialog` was true (no dialog on screen) → away went on.
- Check: `cargo check --workspace --all-targets` (own target, run-heavy 1.0.51): `Finished dev profile in 3.53s`, 0 warnings, 0 errors. No tests run (batch mode).
