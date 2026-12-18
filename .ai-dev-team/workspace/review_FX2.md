# Review FX2 — commit 8ef70432 (team/fx2)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/changes.rs:797 — a late answer still takes the keys from the list after the user moved its cursor, so `k`/`r` act on the diff's file, not the row the user is on
Scenario: Changes list focused (local over a slow disk, or any SSH place). Press Enter on `a.txt` (the diff is read on a thread), then Down to `b.txt` and press `k` to keep b. If the answer for a lands between Down and `k`, `may_take_keys` is true just because `focus == Changes && shown`. `show_diff` makes the diff tab active and sets `Focus::Editor`. The `k` goes to `handle_diff_key` → `target()` = the diff's change, so **a.txt** is kept and hidden silently, and b stays. `r` opens the Revert confirm for a, not b. The same happens when the diff was asked from the palette and the user then opened the list (ctrl+shift+g) and moved in it. The new test `late_diff_answer_under_a_dialog_stays_in_the_background` only lets the answer in after the `r` has opened b's confirm, so this window is never tested. The notes' failure case "answer while the list … still has the keys: existing tests (pass)" applies here, and the defect is present (COST-31).
Fix: let the list branch take the keys only while the list cursor is still on the asked change, e.g. `app.focus == Focus::Changes && app.changes.shown && app.changes.selected().map(Change::key) == Some(change.key())` (pass the answer's change into `may_take_keys`). `k`/`r` then hit the same file either way. Otherwise fill the tab in the background. Test: `ask_diff(a)`, `select(b)` (or press Down), `settle`, then assert the focus is still Changes and a `k` keeps b, not a.

[major] crates/vr-ide/src/commands/explorer.rs:3087 — `created()` now moves the keys into the CHANGES list, where a stray `k`/`r` reaches Keep/Revert, and it breaks D-UX4-16
Scenario: SSH folder, CHANGES list shown, keys in the editor. Palette "New Folder" → type a name → Enter. On a server place the job runs on a thread (`place_jobs::run_on`), so `created()` runs later. Meanwhile the user goes on typing in the editor, or moves to the terminal with ctrl+` and types. When the job answers, `app.focus = side_focus(app)` = `Focus::Changes` takes the keys. The next typed `k` keeps the cursor row silently, and `r` opens a Revert confirm. Before FX2 the keys went to the hidden explorer, which has no Keep/Revert. This is the same "late answer steals the keys" class the row fixes, now pointed at Keep/Revert. Separately, D-UX4-16 says "Explorer commands take the side column back while the changes list shows". The new folder stays selected in the hidden explorer, so the user never sees what was made. The Phase-5 fix was `show_and_focus`. The developer's decision D?(FX2)#2 contradicts an accepted decision and should not stand.
Fix: in `created()` for a folder, call `show_and_focus(app)` when `app.changes.shown` (the explorer takes the column back and shows the new folder, as D-UX4-16 says), and never give `Focus::Changes` from this path. Better still, for a `When::Late`/server answer, move the keys only if they are still where they were (the same `KeysAt` check as `show_diff`). Test: on the list-shown path, assert focus is Explorer, `changes.shown == false`, and the new folder row is selected.

[major, uncertain: depends on an IME with a preedit] crates/vr-ide/src/changes.rs:799 — the "no input since" branch misses IME composition, so a committed word that starts with `k` keeps the diff's file
Scenario: window frontend with an IME that uses a preedit (e.g. Vietnamese Telex in preedit mode, CJK). From the editor, palette "Changes: Open Diff" on an SSH place. The user starts typing a word before the answer arrives. While composing, `vr-window/src/input/ime.rs` (`key()`/`ime_at` Preedit) sends nothing to the app, so `App::input_count` does not move. `KeysAt` still matches, and the answer brings the diff tab forward with `Focus::Editor`. Then the IME commits (e.g. "kiểm ") as `Char` key events into the diff tab, and the first `k` reaches `handle_diff_key` → Keep, silently.
Fix: count IME activity as input. Have the window frontend call an `App::note_input()` (or bump `input_count`) on every `Ime::Preedit`/`Commit`, or have `KeysAt` also hold "a preedit is open". Unit test: record the request, simulate a preedit, deliver the answer, and assert the active tab is unchanged.

## Checked and fine
- Mouse presses, pastes and keys all go through `route_key`/`handle_paste`/`route_mouse` and bump the count. Events are handled before `background_pass` in the same `step`. A window focus change, terminal output or wheel scroll moves no keys. The palette closes (restoring `prev_focus`) before `run_command`, so its Enter is counted before `open_diff` records `KeysAt`.
- `App::modal_open` is the same expression as before in `route_key`. The background fill never calls `set_active`.
- `RowGit::of` is the identical table, and `GitState::row_git` behaviour is unchanged. `Change::row_git` matches `letter()` (a missing Modified file reads D).
- Focus cycle: Editor/FindBar → Changes (when shown) → Terminal (with a terminal) → Editor. Search/Explorer arms are unchanged.
- Minors b, c and d are closed as asked. No existing test was changed or removed.

Note (no finding): with the diff tab active and focused, a newer answer replaces its content under the user whether or not it takes the keys. A `k` typed in that frame keeps the new file. This was so before FX2.

## Files read
crates/vr-ide/src/changes.rs (55-80, 520-560, 600-700, 785-870, 885-945, 1715-1790), crates/vr-ide/src/app.rs (255-268, 1465-1500, 1594-1700), crates/vr-ide/src/commands/explorer.rs (1783-1825, 2880-3110, 4534-4570), crates/vr-ide/src/commands/palette.rs (105-125, 215-265), crates/vr-ide/src/event_loop.rs (305-355), crates/vr-window/src/input/ime.rs (135-190), crates/vr-ide/src/ui/explorer.rs (98-145), crates/vr-ide/src/place_jobs.rs (222-252), crates/vr-ide/src/changes_tests.rs (new tests), full diff of 8ef70432; workspace 04_dev_FX2.md, 06_final_review.json, decisions.md D-UX4-8..22.

## Rule check FX2
| Rule | Status | Evidence |
|---|---|---|
| FX2 major (late diff answer steals keys) closed | fail | terminal/palette/dialog/other-tab paths closed (changes.rs:793-800, tests); list-cursor path open (changes.rs:797), IME gap (changes.rs:799) |
| minor a (focus cycle / created) | fail | focus_cycle fixed (explorer.rs:4553); created() → Focus::Changes (explorer.rs:3087) opens a new Keep/Revert path |
| minor b (internal id in warning) | pass | app.rs:1127-1133 via `diff_tab_name`; test edit_in_the_diff_tab_names_the_tab_as_shown |
| minor c (selection-by-focus, status colours) | pass | changes_view.rs:43-47, 92-99 match ui/explorer.rs:100-139 |
| minor d (guides/bracket on diff tab) | pass | editor_view.rs:340-353, 434, 549 |
| EASE-4 stray key cannot reach Keep/Revert after a focus change (local + SSH) | fail | findings 1-3 |
| D-UX4-8 / D-UX4-12 / D-UX4-20 | pass | keep/revert code and keys unchanged |
| D-UX4-16 | fail | created() leaves the list in the column and the new folder hidden (finding 2) |
| D-UX4-13 / D-UX4-17 | pass | guides kept off the diff tab only; RowGit::of identical mapping |
| USER-13 | pass | ownership decided in code (`may_take_keys`) |
| Tests not weakened | pass | diff adds tests only; no assertion removed |
| BASE-3 (test for changed behaviour) | fail | no test for the answer arriving after a list cursor move |
| COST-31 | fail | failure case "answer while the list still has the keys" marked covered while the defect is present |
| BASE-16 reuse | pass | modal_open, git_tint, RowGit::of, input_count reused |

CHANGES_REQUESTED FX2
