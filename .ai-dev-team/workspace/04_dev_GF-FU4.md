# GF-FU4 gate regression after FU4: find box at 40x4 with the terminal shown (fix, opus)
Base master 86a7523a.

## Reproduce (BASE-37)
`cargo test -p vr-ide --lib find_tests::` → 1 failed: `the_box_fields_keep_their_rows_with_the_terminal_shown` (find_tests.rs:834, `find_bar.height` 0, expected 1). Log: qa-artifacts/GF-FU4/red.log.

## Root cause
- 40x4, panel shown: tab row 1, status 1, editor column 2 rows; `place_terminal` gives the panel both rows, so `layout.editor` is empty.
- FU4 `App::part_drawn(Focus::Editor)` is false there (the panel took all editor rows). `input_to_drawn_part` asks `stand_in()`: the test panel has no tab and the side column is hidden, so `None` → Ctrl+F is dropped and the find box never opens (field stays closed, layout `find_bar` h0).
- The layout is right: once open, `place_find_box` runs before the panel (D275) and the box gets 1 row (`part_drawn(FindBar)` = find_bar + editor + panel rows below >= 2 is already true at 40x4).

## Decision
Both rules hold if Ctrl+F / Ctrl+R are read as keys for the find box, not the editor: the box is a part of its own (Focus::FindBar / Search) that the window draws, and opening it changes no text. So a chord the keymap binds in the editor to `find.open` or `find.replace_open` goes through while the editor area has no cells but the box would have its row. Every other key of an undrawn editor still goes to the stand-in or is dropped (D-UX4-34); the box keeps its own guard (a replace field with no row gets no keys). Below the box's minimum (40x3) Ctrl+F still opens nothing. The exception applies only while the editor itself has the keys; a stand-in part (a terminal tab) keeps its own Ctrl+F.

## Progress
- reproduced red (above); read app.rs route_key / part_drawn / input_to_drawn_part / stand_in, ui/layout.rs compute / place_find_box / place_terminal, commands/find.rs open / replace_open, FU4 notes.
- code: app.rs `opens_drawn_find_box` + `input_to_drawn_part(key: Option<&KeyEvent>)` (paste passes `None`); test added in find_tests.rs; rustfmt on the 2 files.
- related run green, 2 red-proof mutations, full vr-ide run + clippy + fmt check green.

- Files changed: crates/vr-ide/src/app.rs, crates/vr-ide/src/find_tests.rs
- Tests added: find_tests.rs::only_the_find_chords_pass_an_editor_with_no_rows
- Deviations from the plan: none; the failing test's assertions are unchanged.
- Out-of-scope issues noticed: none.

## Failure cases
- Ctrl+F / Ctrl+R in an editor with no rows, box gets a row (40x4, panel shown): test find_tests.rs::the_box_fields_keep_their_rows_with_the_terminal_shown (the gate failure, now green)
- the same window, a typed letter, Enter and a paste for the undrawn editor change no text: test find_tests.rs::only_the_find_chords_pass_an_editor_with_no_rows
- a window where the box gets no row (40x3): Ctrl+F / Ctrl+R open nothing, focus stays: same test
- the hidden replace field gets no keys at 40x4 (typing goes to the query, Enter does not replace): test the_box_fields_keep_their_rows_with_the_terminal_shown
- a stand-in part already holding the keys (terminal tab): its own Ctrl+F is kept — the exception requires `focus == Editor`; covered by FU4 tests changes_tests.rs::diff_keys_go_to_the_panel_that_took_the_editor_area_and_come_back (green)
- client-screen / server / file cases: n-a: key routing only, no data, request or write

## Red proof
- the gate test was red on 86a7523a (red.log: find_bar.height left 0, right 1) and is green after the fix.
- new test, mutation 1 (drop `self.part_drawn(Focus::FindBar)` from `opens_drawn_find_box`): red at find_tests.rs:872 (40x3 opened the box) — mut1.log.
- new test, mutation 2 (`key.is_none_or(...)`, the paste passes): red at find_tests.rs:863 "nothing typed unseen" — mut2.log.
- app.rs restored from qa-artifacts/GF-FU4/app.rs.fixed by `cp`, `cmp` clean.

## Commands run (trimmed)
- related: `cargo test -p vr-ide --lib -- find_tests:: changes_tests:: terminal_full_tests::` → `test result: ok. 124 passed; 0 failed; 4 ignored`
- `cargo test -p vr-ide --no-fail-fast` (run-heavy, gate target dir) → exit 0; lib `ok. 2025 passed; 0 failed; 11 ignored`; askpass_child 8, desktop_cli 3, exec_stress 1, remote_guard 36 (1 ignored), ssh_e2e 15, ssh_sources 15, others 2+2 — all ok, 0 failed. Log full.log.
- `cargo clippy -p vr-ide --all-targets -- -D warnings` → exit 0 (`Finished dev profile`). `cargo fmt -p vr-ide -- --check` → exit 0, no output.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| "is the box drawn" | app.rs | reused `App::part_drawn(Focus::FindBar)` |
| chord → command lookup | app.rs route_key (explorer branch) | reused `chord_from_key` + `Keymap::command_for_in` |
| test helpers | find_tests.rs | reused `app_with_file`, `draw`, `typ`, `text`, `ctrl`, `key` |

## Self-review
- The only key that now passes an undrawn editor is a chord the keymap binds in the editor to `find.open` / `find.replace_open`, and only while the box itself would be drawn; everything else keeps D-UX4-34 (stand-in or dropped). The box's own guard keeps the hidden replace field from keys.
- A user rebinding find.open is honoured (keymap lookup, not a fixed key).
- Pastes never take the exception (`None`).

The rule table of this task is the one at the end of the notes: one row per rule, brought up to date in round 3.

## Round 3 (escalation)
Base fa9dde23 (round 2). Tools available: Bash, Read, Edit, Write, Skill, Agent, ToolSearch, SubagentHandback.

### Failure cases (round 3, written before the code)
- strip terminal shown in the editor area + panel tab, editor rows all taken (40x6), focus Editor, ctrl+r / ctrl+f: test find_tests.rs::a_find_chord_reaches_no_strip_terminal_under_the_panel (the strip's tty echoes nothing, no box, keys at the panel)
- `[editor] "enter" = "find.open"` at 40x4 with the panel: test find_tests.rs::a_key_rebound_to_the_find_box_edits_no_hidden_file (text unchanged, box open)
- the same binding at 40x3 (the box gets no row): same test, second half (nothing opens, text unchanged)
- a dialog over the undrawn editor, and a terminal tab's rename field open: test find_tests.rs::the_find_chords_leave_a_dialog_and_a_rename_field_their_keys
- paste bypass: test find_tests.rs::only_the_find_chords_pass_an_editor_with_no_rows (round 2, kept; the paste passes no key)
- stand-in already holding the keys: test find_tests.rs::a_find_chord_reaches_no_strip_terminal_under_the_panel (second chord, typed while the panel holds the keys) + changes_tests.rs::diff_keys_go_to_the_panel_that_took_the_editor_area_and_come_back
- full-screen terminal: test terminal_full_tests.rs::a_full_screen_ssh_tab_keeps_its_keys_with_the_panel_shown (every part counts as drawn, the gate is never asked)
- 40x3, default keymap: test find_tests.rs::only_the_find_chords_pass_an_editor_with_no_rows (round 2, kept)
- client-screen / server / file cases: n-a: key routing only, no data, request or write

### Progress (round 3)
- read round-2 notes and review, app.rs route_key / gate, terminal.rs handle_key / rename_key / legacy_toggle / covered, find.rs open / replace_open / handle_key, layout.rs; copies app.rs.r2, find_tests.rs.r2 in qa-artifacts/GF-FU4.
- tests written (3 in find_tests.rs + the `bind_enter_to_find` helper), run against round 2: 2 red for the right reason, the guard test green (r3-red.log).
- code: app.rs `find_box_command` replaces `opens_drawn_find_box`; `input_to_drawn_part` runs the command; rustfmt on the 2 files; focused run green (r3-green.log); 3 mutations red (r3-mut1..3.log), app.rs restored by `cp` from app.rs.r3, `cmp` clean.

### Reproduce (BASE-37), on fa9dde23 — qa-artifacts/GF-FU4/r3-red.log
- `a_find_chord_reaches_no_strip_terminal_under_the_panel` FAILED at find_tests.rs:920 `the hidden program got a key: ready / ^R`: the strip's tty (a real `/bin/sh` behind the strip tab) echoed the ctrl+r written to it.
- `a_key_rebound_to_the_find_box_edits_no_hidden_file` FAILED at find_tests.rs:936 `no line added unseen`, left `"\nfoo bar\nfoo\n"`: Enter bound to find.open added a line to the undrawn file.

### Root cause
Round 2 answered "may this key go on down the router?" from the key's keymap binding, but the router below the gate does not dispatch on the binding. It dispatches on the focus, and the focus was left on the undrawn editor. Between the gate and the keymap lookup, `route_key` has readers that take a key for the editor area before the keymap is asked: `terminal::handle_key` (the strip terminal shown there, finding 1), `changes::handle_diff_key` and `edit::handle_builtin_key` (finding 2), plus `welcome_ws::handle_key`. So "bound to find.open in `[editor]`" never meant "will run find.open": whichever reader came first acted on the part with no cells. The exception was also asked without regard to what else owned the keys (an editor-strip terminal, a dialog, a rename field).

### Change
- The gate decides what the key does, not only whether it passes: `App::find_box_command` returns the command (`find.open` / `find.replace_open`) and `input_to_drawn_part` runs it with `run_command` and reports the input as going no further. No reader of the router sees the key, so nothing can act on the editor area with it.
- `find_box_command` is `None` unless a file editor has the keys and nothing reads them before it: focus `Editor`, `!modal_open()` (dialog, folder picker, palette, right-click menu, SSH form), no terminal tab's rename field open, `terminal::shown_editor` is `None` (no strip terminal in the editor area), and `part_drawn(FindBar)`. In every other case the key takes the D-UX4-34 path of every other key: the drawn stand-in, else dropped.
- Paste still passes no key (`None`), so it never runs a command.
- commands/terminal.rs is not touched: the rename-field check uses the public `TerminalPanel::rename_field` over the panel's and the strip's tabs.

### Replies to review_GF-FU4.md
1. [major] ctrl+f / ctrl+r into a hidden editor-strip terminal — fixed. `shown_editor(self).is_some()` turns the exception off; the key goes to the drawn panel tab (stand-in) as before round 2. Test `a_find_chord_reaches_no_strip_terminal_under_the_panel`: the strip's tty echoes only the marker, no box, focus Terminal, `unseen_focus` (Editor, Terminal).
2. [major] a user binding of the find box to a key the editor reads itself edits the hidden file — fixed. The command is run at the gate; the raw key is not passed on. Test `a_key_rebound_to_the_find_box_edits_no_hidden_file`: text unchanged, box open, `find.open` ran; at 40x3 nothing opens and the text is unchanged.

### New states (round 3)
None: no field, thread, cache or branch that outlives the key. `find_box_command` is a pure read; the command it names runs through `run_command` (place guard, `unseen_focus` cleared, error to a notice) like every keymap command.

### Red proof (round 3)
- 2 tests red on fa9dde23, green after (above; r3-red.log → r3-green.log).
- guard test `the_find_chords_leave_a_dialog_and_a_rename_field_their_keys` (green on round 2, where the raw key still met the dialog and the rename field), by mutation of app.rs:
  - mutation 1, drop `|| self.modal_open()`: red at find_tests.rs:968 (the box opened behind the quit dialog) — r3-mut1.log
  - mutation 2, drop `|| renaming`: red at find_tests.rs:985 `Enter saved the name` — r3-mut2.log
- mutation 3, drop `|| commands::terminal::shown_editor(self).is_some()`: `a_find_chord_reaches_no_strip_terminal_under_the_panel` red at find_tests.rs:924 (focus Search: the box opened over the hidden strip terminal) — r3-mut3.log
- app.rs restored from qa-artifacts/GF-FU4/app.rs.r3 by `cp`, `cmp` clean after the last mutation.

### Files changed (round 3)
- crates/vr-ide/src/app.rs
- crates/vr-ide/src/find_tests.rs

### Tests added (round 3)
find_tests.rs: a_find_chord_reaches_no_strip_terminal_under_the_panel, a_key_rebound_to_the_find_box_edits_no_hidden_file, the_find_chords_leave_a_dialog_and_a_rename_field_their_keys. Kept green: the_box_fields_keep_their_rows_with_the_terminal_shown (gate), only_the_find_chords_pass_an_editor_with_no_rows (round 2).

### Reuse (round 3)
| Needed | Looked in | Result |
|---|---|---|
| "something modal owns the keys" | app.rs | reused `App::modal_open` |
| "a strip terminal is in the editor area" | commands/terminal.rs | reused `terminal::shown_editor` |
| "a rename field is open" | commands/terminal.rs | reused `TerminalPanel::rename_field` (public), no new accessor |
| a strip tab with a real tty | terminal_tests.rs, changes_tests.rs | reused `TermTab::fake_editor`, `set_term`, `printed_term`, `fake_tab`, `show_editor_tab` |
| a user keymap in a test | app_tests.rs | `Keymap::load(Some(path))` as there; helper `bind_enter_to_find` in find_tests.rs |

### Self-review (round 3)
- Owners of the keys ahead of the editor in `route_key`, each checked against the predicate: dialog, SSH form, folder picker, right-click menu, palette (`modal_open`); rename field (`rename_field`); strip terminal (`shown_editor`); `legacy_toggle` (NUL: returns false when the keymap binds ctrl+space, so a find binding on it is the keymap's either way); welcome list (skips bound keys). The diff keys and the editor's built-in keys are the readers the command now goes around.
- One difference from a drawn editor is left on purpose: Esc bound to the find box while a notice shows opens the box without dismissing the notice first. Nothing hidden is acted on; the notice stays shown.
- A remote window: `run_command` applies the place guard to `find.open` / `find.replace_open` as for the keymap path.
- The gate test's and the round-2 test's assertions are unchanged; find_tests.rs has additions only.

### Out-of-scope issues noticed (round 3)
- ui/find_bar.rs:138 takes the cursor off a replace field with no row at draw time. In one batch of keys (no frame between) ctrl+r on a seeded query puts the cursor in that field and the next typed keys go to it until the frame; Enter there only asks (Replace: One / All / Cancel). True for any window too short for the replace row, with or without the panel; not key routing to an undrawn part of the window.

### Commands run (round 3, trimmed)
- red, on fa9dde23 + the new tests: `cargo test -p vr-ide --lib -- find_tests::a_find_chord find_tests::a_key_rebound find_tests::the_find_chords_leave find_tests::only_the_find_chords find_tests::the_box_fields_keep` → `test result: FAILED. 3 passed; 2 failed` (r3-red.log)
- green, same command after the fix → `test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 2034 filtered out` (r3-green.log)
- `cargo test -p vr-ide --no-fail-fast` (run-heavy, gate target dir, background) → exit 0; lib `test result: ok. 2028 passed; 0 failed; 11 ignored`; askpass_child 8, desktop_cli 3, exec_stress 1, remote_guard 36 (1 ignored), ssh_e2e 15, ssh_sources 15, others 2 + 2 — all ok, 0 failed (r3.log)
- `cargo clippy -p vr-ide --all-targets -- -D warnings` → exit 0, `Finished dev profile` (r3-clippy.log)
- `cargo fmt -p vr-ide -- --check` → exit 0, no output (r3-fmt.log)
- `rustfmt --edition 2024 crates/vr-ide/src/app.rs crates/vr-ide/src/find_tests.rs` → `git status`: those 2 files only under crates/

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | 2 files: the gate in app.rs, 3 tests + 1 helper in find_tests.rs; commands/terminal.rs and explorer_icon_tests.rs untouched |
| BASE-3 | pass | 2 tests red on fa9dde23 for the reviewed defects (r3-red.log), green after; the guard test red under mutations 1 and 2 |
| BASE-6 | pass | doc comments of 3 lines, one 1-line comment at the run; none tells history |
| BASE-11 | pass | no checkout/restore/stash/switch; mutations undone by `cp` from app.rs.r3 |
| BASE-14 | pass | the mutation runs and the full run ended as background tasks, each output read once, no polling |
| BASE-24 | pass | no git add / commit |
| BASE-37 | pass | both findings reproduced as failing tests before the fix (Reproduce section) |
| BASE-38 | pass | rustfmt on app.rs and find_tests.rs only |
| BASE-51 | pass | app.rs.r2 / find_tests.rs.r2 / app.rs.r3 in qa-artifacts/GF-FU4; restored by `cp`, `cmp` clean before hand-back |
| BASE-54 | pass | logs and copies in qa-artifacts/GF-FU4 only; build in the shared GATE-UX4 target; nothing removed |
| BASE-56 | pass | one predicate rewritten, one call site; no new state |
| COST-5 | pass | nothing left running: both background tasks exited 0, `pgrep` finds no cargo, rustc or test shell |
| COST-8 | pass | Edit tool for code and tests, one perl pass on the test file, perl one-liners for the mutations |
| COST-26 | pass | focused find_tests runs for red/green and mutations; the full vr-ide run once, as the brief's command |
| COST-31 | pass | Failure cases written before the code; Self-review and New states sections |
| EASE-4 | pass | a hidden strip terminal gets no byte, a hidden file no edit; the box opens only where it is drawn (3 new tests + the 2 kept) |

D-UX4-34 (decision, not a rule row): every key but the editor's own find chord keeps the stand-in / dropped path; the find chord runs as a command only when a file editor has the keys and nothing else reads them first.

n-a: BASE-7 (no commit) · BASE-16 table above · BASE-17, BASE-28 (no dependency change) · BASE-21 (no secrets) · BASE-23 (key and paste paths both go through input_to_drawn_part)

DONE GF-FU4
