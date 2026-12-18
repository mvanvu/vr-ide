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

## Re-check R1 — diff 8ef70432..2187f6d6

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

### Earlier findings
- Major 1: closed. `may_take_keys` (changes.rs:775-784) no longer has the list shortcut. Down is an input, so the answer stays in the background and `k` keeps the cursor row. Test changes_tests.rs:1246 checks which file was kept by name (b, then c), in both halves.
- Major 2: the D-UX4-16 part is closed (explorer.rs:3092; test :1205 checks focus, `shown`, `visible` and the selected row). The late SSH path with the keys in the editor is closed (test :1219: cut link, `pending == 1`, Right typed, focus and tab kept). One new route is still open: R1-1.
- Major 3: closed in the app (app.rs:1634-1653: `keys_unmoved` is false while composing) and wired in the runner (vr-window/src/app.rs:437, 458-463, 474-477). Preedit, Commit, empty Preedit, Disabled, a key held by a composition, Esc and focus loss all report. The runner wiring has no test: R1-3.

### Findings

[major] crates/vr-ide/src/commands/explorer.rs:3092 — a late new-folder answer under the palette hides the list but leaves the palette's saved focus on it. Esc then gives the keys to the hidden list, where `k` keeps a row the user cannot see
Scenario: SSH place. New Folder → name → Enter (the job runs on a thread). Before it answers, the user opens CHANGES (focus Changes), then the palette (`prev_focus = Changes`). The answer lands: `take_side_column` sets `changes.shown = false`. The focus is Palette, so the `|| app.focus == Focus::Changes` clause at :3098 does not fire. Esc → `palette::close` (palette.rs:121) sets `focus = Changes` with the list hidden. `route_key` (app.rs:1566) sends the keys to `changes::handle_key` without checking `shown`. `k` keeps the hidden cursor row silently, and `r` opens a Revert confirm for a file in no visible list. Before round 1, `created()` never hid the list, so it could not reach this state. The same happens on a local place when the job is deferred behind another job on the same path (place_jobs.rs:239, `When::Late`). The round-1 "New states" list does not include "list hidden while a saved focus points at it".
Fix: in `take_side_column`, move any focus that points at the list to the explorer. Set `app.focus = Focus::Explorer` when it is `Changes`, and do the same for `app.palette`'s `prev_focus`; `created()` then keeps only its `keys_unmoved` check. As a guard, route `Focus::Changes` keys to `changes::handle_key` only while `changes.shown`. Test: SSH, `link().cut()`, `new_folder`, focus Changes, open the palette, `heal`, wait, Esc. Assert focus Explorer, then `stray_keys_keep_and_revert_nothing`.

[major, predates FX2: the leader may move it to its own row] crates/vr-ide/src/changes.rs:779 — after Esc or Focus Next Part from the list into the active diff tab, a late answer swaps the file under the keys, and `k`/`r` act on it
Scenario: the diff tab of x.txt is active in the editor area, with the keys in the list. Enter on a.txt (SSH, late answer), then Esc (list Esc → `Focus::Editor`, changes.rs:1726), Focus Next Part with no terminal, or a click in the diff text. The diff tab of x now has the keys, so `diff_active` is true. The answer lands: `may_take_keys` returns true through `diff_active`, and `show_diff` writes a's diff into the same tab (changes.rs:837). The user's next `k`, meant for x, keeps a, and `r` opens a's Revert confirm. This is the brief's "stray k/r after a focus change" class. Round 0 recorded the content swap only as a note and did not cover this focus-change path.
Fix: in `show_diff`, when the diff tab already has the keys but `!keys_unmoved(from)` and the shown change differs from the answer's, record `swapped_at = input_count`. In `handle_diff_key`, a `k`/`r` that is the first input since the swap (`input_count == swapped_at + 1`) shows an info ("the diff now shows a.txt") and acts on nothing. Test: open x's diff, go back to the list, `ask_diff(a)`, Esc, `settle`, then `k`. Assert `kept_count == 0` and the info is shown; a second `k` keeps a.

[minor] crates/vr-window/src/app.rs:458 — the runner's IME wiring (which events count as input, the held-key case, focus loss) has no test. The red proof stubbed only `App::ime_input`, so dropping a runner call stays green.
Fix: move the decision into `input/ime.rs` (`key()`/`ime_at()` also return "counts as input" and the composing state) and test it beside the existing ime tests. The runner only forwards it.

### Checked and fine
- Palette route: an open palette is `modal_open`, so the answer stays in the background. A click on a row is counted before `open_diff`, so its diff comes forward with the clicked row. Focus Next Part is an input (apart from R1-2). Key releases are not counted. `side_focus` and `KeysAt::now` are gone, and `Server::link` is used by the SSH test.
- Oracles: the only test removed asserted the withdrawn decision. Its replacement asserts D-UX4-16. The new tests check the kept file by name and use the unchanged `stray_keys_keep_and_revert_nothing` helper.

### Files read
round-1 diff (all 8 files); changes.rs at 2187f6d6 (495-632, 745-935, 1706-1775); app.rs (1490-1515, 1555-1600, 1632-1725); commands/explorer.rs (1817-1830, 3020-3110, 4554-4573, handle_builtin_key keys); commands/palette.rs (85-125); place_jobs.rs (222-252); vr-window/src/app.rs (415-480); vr-window/src/input/ime.rs (95-240); changes_tests.rs (17-80, 1020-1060, 1188-1311); remote_git_tests.rs (80-100); decisions.md D-UX4-16; user-rules.md USER-20.

### Rule check FX2 (R1)
| Rule | Status | Evidence |
|---|---|---|
| Major 1 closed (cursor moved → background, k/r on cursor row) | pass | changes.rs:775-784; changes_tests.rs:1246 |
| Major 2 closed (D-UX4-16; late SSH answer keeps the keys) | fail | D-UX4-16 and editor path pass (explorer.rs:3092-3100, tests :1205, :1219); palette-restore route open (R1-1) |
| Major 3 closed (IME counts as input) | pass | app.rs:1634-1653; vr-window app.rs:437, 458-477; tests :1283 and window_frontend_tests ime_activity_counts_as_input; runner untested (R1-3, minor) |
| EASE-4 no stray k/r route to Keep/Revert (palette, click, focus-next; local + SSH) | fail | R1-1 (new), R1-2 (predates FX2) |
| D-UX4-16 | pass | take_side_column in created() and show_and_focus |
| BASE-20 dead code | pass | side_focus and KeysAt::now removed, no callers left; Server::link used |
| BASE-3 test for changed behaviour | fail | no test for a late folder answer under the palette (R1-1); runner IME wiring (R1-3) |
| Tests not weakened vs round 0 | pass | the only test removed asserted the withdrawn decision; the new oracles check the kept file by name |
| BASE-16 reuse | pass | take_side_column shared; keys_at/keys_unmoved shared by changes and explorer |
| COST-31 | fail | "New states (round 1)" misses "list hidden while palette prev_focus = Changes" (R1-1) |
| USER-13 | pass | ownership decided in code |
| USER-20 (reviewer reviews by reading) | pass | no cargo run in this review. Developer side: test/clippy runs were made at the leader's brief; the developer reports this as BLOCKED, and the leader must record it |

CHANGES_REQUESTED FX2

## Re-check R2 — diff 2187f6d6..1e234bf7

### Earlier findings
- R1-1: closed. `take_side_column` (explorer.rs:1827) moves `focus` and the open palette's `prev_focus` off the list. `created()` reads `keys_unmoved` before the column changes (:3104). `route_key` gives keys to the list only while `changes.shown` (app.rs:1566-1572). The other code that hides the list (`review()` toggle, `explorer.toggle`) sets the focus itself and runs with the palette closed. Tests changes_tests.rs:1391 and :1435.
- R1-2: closed for plain `k`/`r` in the diff tab (changes.rs:801-813, 1762). A same-file refresh keeps the mark, a waited answer clears it, and `close_diff_of` drops it with the diff. Existing `open_diff_of` users are all waited, so they get no mark. The palette and keymap entry to the same defect is still open: R2-1.
- R1-3: closed. `ImeInput::take_activity` (ime.rs:130, set at :141, :156, :220) is tested in ime/tests.rs. The runner forwards it once after the match (vr-window app.rs:499). `window_event` has no return after `live` is taken, so no event skips the forward.

Trade-off: the mark holds until the first `k`/`r` in the tab, not the first input. Accepted. "First input" would be cleared by unrelated typing (terminal, editor) after a background swap, and by a blind Down before `k`. The cost is one extra key once per unseen swap, and the notice (en/vi, `{path}` in both) says why.

### Findings
[major, predates FX2 like R1-2] crates/vr-ide/src/changes.rs:1762 — the swap mark guards only plain `k`/`r`. The palette's "Changes: Keep" / "Changes: Revert", or a user keymap chord for them, still acts on the swapped file
Scenario: the diff tab of x.txt is active with the keys, and a.txt's diff is pending (asked from the list before, SSH). The user opens the palette there to keep x and types "keep". The answer lands under the palette: it is modal, so `take` and `waited` are false, `swapped = true`, and the tab now holds a's diff. Enter on "Changes: Keep": the palette closes (focus Editor, `diff_active`), then commands/changes.rs:41 calls `changes::keep` (changes.rs:894). `target()` = a.txt, which is kept and hidden silently; the mark stays set. Revert asks a confirm that names a, so only Keep is silent.
Fix: move the guard into `keep()` and `revert()`. When `diff_active(app)` and the shown diff is `swapped`, call `name_swapped_file` and return. Then drop the arm in `handle_diff_key`, so one guard covers every entry. Test: `open_diff_of(c)`, `ask_diff(a)`, Esc, `settle`, `run_command("changes.keep", CmdArgs::None)`. Assert `kept_count == 0` and the notice is shown; a second run keeps a.

### Red proof by reading (each against 2187f6d6)
- :1391: Esc restores `prev_focus = Changes`, so `assert_eq!(focus, Explorer)` fails. Its second half is green on the base too (the old `|| focus == Changes` clause), which is fine as a guard.
- :1435: the base `route_key` has no `shown` check, so `k` keeps a.txt and `kept_count == 0` fails.
- :1490 and :1518: with no swap arm, the first `k` keeps a.txt and `kept_count == 0` fails. In the `r` half, the first `r` opens the confirm, so `dialog.is_none()` fails.
- ime/tests.rs `typing_through_the_input_method_is_reported_once`: `take_activity` does not exist on the base, so the test does not compile (E0599). That is a valid red.
- :1525 is green on both by design (the normal flow).
The proof is sound. Tests are not weaker: no assertion was removed, and the new oracles name the kept file and the asked Revert file.

### Files read
round-2 diff (all 9 files); changes.rs at 1e234bf7 (598-612, 1755-1785); commands/changes.rs (1-50); commands/explorer.rs (1775-1800); vr-window/src/app.rs (395-505); changes_tests.rs (930-1016, 1137-1158, 1391-1535); 04_dev_FX2.md `## Fix round 2`.

### Rule check FX2 (R2)
| Rule | Status | Evidence |
|---|---|---|
| R1-1 closed | pass | explorer.rs:1827, 3104; app.rs:1566-1572; tests :1391, :1435 |
| R1-2 closed | fail | plain k/r closed (changes.rs:801-813, 1762; tests :1490, :1518, :1525); palette/keymap Keep open (R2-1) |
| R1-3 closed | pass | ime.rs:130-220; vr-window app.rs:499; ime/tests.rs typing_through_the_input_method_is_reported_once |
| EASE-4 no stray route to Keep/Revert | fail | R2-1 |
| Swap-mark trade-off | pass | safe direction, one extra key, notice in en+vi |
| Red proof sound (by reading) | pass | see above |
| Tests not weakened | pass | additions only |
| BASE-20 | pass | runner `held` local and `Ime` import removed; no dead code left |
| BASE-3 | fail | no test for Keep through the command on a swapped diff (R2-1) |
| COST-31 | pass | round-2 failure cases and new states listed, each with a test |
| USER-20 | pass | reviewer read only; developer ran one cargo check |

CHANGES_REQUESTED FX2

## Re-check R3 — diff 1e234bf7..2e88c31b (escalation)

### Callers walked (my own grep at 2e88c31b)
- `keep_change` is called only from `keep()` (changes.rs:960), and `ask_revert` only from `revert()` (:1054). Both take their file only from `target()` (:592).
- `keep()` and `revert()` are called only from `changes::handle_key` (list; app.rs:1571, only while `shown`), `handle_diff_key` (app.rs:1599, only while `diff_active`) and the `changes.keep` / `changes.revert` commands (commands/changes.rs:41, 46: palette, keymap chord, `[terminal]` chord).
- The only other route to a revert is `DialogAction::ChangesRevert` → `answer_revert` (dialog.rs:210). Its file is bound when the confirm is asked, and the confirm names it.
- So `target()` is the single picker. Every key enters through `handle_key_at`, and every click through `handle_mouse_at` (event_loop.rs:312/317, and the window frontend through `event_loop::step`). Both are wrapped by `before_input`/`after_input` (app.rs:1485-1487, 1713-1715).

### Earlier finding and H1–H4
- R2-1: closed. The `swapped` guard is in `target()` (:592-610) and the arm in `handle_diff_key` is gone, so every caller above passes it. Tests :1559, :1566, :1573, :1580, and :1589 (my scenario as reported: the answer lands under the palette, then `palette::close` and `changes.keep`).
- H1/H2: closed. `list_drawn` (:612) requires `shown && !full_screen`. `full_screen` (terminal.rs:2226) is true only while that terminal keeps the keys and no dialog is open, which matches what is drawn. Test :1655.
- H3 a/b/c: closed. `diff_drawn` (:622) reads `shown_editor` (terminal.rs:847). `may_take_keys` (:839), `target` and `close_diff_of` (:989) all go through `diff_active`. `set_active` drops `editor_term` (app.rs:1030), so the red of :1685 holds. Tests :1685 and :1714.
- H4: closed. `note_unasked_keys` (:640) runs at the start of `tick`, in `before_input` and in `target()`. `close_doc` (app.rs:1047) leaves `active` on the index, and the neighbour slides into it, so in test :1738 the diff tab gets the keys on the revert answer. The next `k`'s `before_input` marks it.

### Normal flows (traced)
- A diff asked and waited for: `show_diff` with `waited` sets `diff_had_keys = true` (:939), and the next tick sees `has && had`, so there is no mark. `k` acts at once (:1622 and every `open_diff_of` user).
- Keep from the palette on a diff already seen: `diff_gets_keys` reads `prev_focus`, so it stays true while the palette is open and nothing is marked.
- The user's own moves into the diff tab (Esc from the list, a tab click, a chord, Focus Next, ctrl+w onto it) are recorded by `after_input`.
- Typing in the editor or terminal: `before_input`/`after_input` only read focus/active/`editor_term` and write one bool on the changes view, so nothing changes for other parts.
- The unasked arrivals (an answer closes the tab, a terminal exits) happen on a tick and are marked: the safe direction.

### Red proof by reading (each against 1e234bf7): sound
- :1559 and :1573: `changes.keep` → old `target()` → a.txt is kept, so `kept_count == 0` fails.
- :1566 and :1580: the first command opens the confirm, so `dialog.is_none()` fails.
- :1589: after `palette::close` the old `target()` = a.txt, so it is kept.
- :1655: the hidden list falls back to `selected()`, so a.txt is kept with no notice, and the notice assert fails (left `[]`).
- :1685: `diff_active` is true under the strip, `set_active` drops `editor_term`, so `editor_has_keys` fails.
- :1714: `close_diff_of` sets `Focus::Changes`, so the focus assert fails.
- :1738: there is no mark, so the first `k` keeps a.txt.
- Each new test reaches its asserted state on 2e88c31b by the traces above.
- Tests are not weakened. The swap helper now takes the action as a parameter with every assertion kept. The `r` half moved into a helper with one assertion added (notice names b.txt). No assertion was removed.

### Findings
None. H5 is out of scope (D-UX4-32). The out-of-scope items in the notes (`changes.open` with a hidden list; parts with no cells) are not Keep/Revert routes. They go to the leader's board.

### Files read
round-3 diff (app.rs, changes.rs, changes_tests.rs); changes.rs at 2e88c31b (target, list_drawn, diff_active, diff_drawn, diff_gets_keys, note_unasked_keys, before/after_input, show_diff, keep, revert, handle_diff_key); app.rs (1027-1080, 1478-1490, 1700-1716); terminal.rs (840-960, 2220-2250, 2378-2392); event_loop.rs (300-325); changes_tests.rs (1440-1790); 04_dev_FX2.md `## Fix round 3 (escalation)`; caller grep of keep/revert/keep_change/ask_revert/ChangesRevert/handle_key_at/handle_mouse_at.

### Rule check FX2 (R3)
| Rule | Status | Evidence |
|---|---|---|
| R2-1 closed (Keep/Revert by palette/keymap on a swapped diff) | pass | changes.rs:592-610; tests :1559, :1566, :1573, :1580, :1589 |
| H1/H2 closed (hidden list, list under full-screen terminal) | pass | changes.rs:612; test :1655 |
| H3 closed (strip terminal over the diff tab) | pass | changes.rs:618-628; tests :1685, :1714 |
| H4 closed (diff tab gets the keys unasked) | pass | changes.rs:640-660, tick, app.rs:1485-1487, 1713-1715; test :1738 |
| target() is the only path to Keep/Revert | pass | caller walk above |
| Normal flows unaffected | pass | waited → `diff_had_keys` (:939); palette `prev_focus`; `after_input` on every key/click |
| EASE-4 no stray route to Keep/Revert (local + SSH) | pass | all routes pass `target()`; SSH tests :1573, :1580 |
| Red proof sound (by reading) | pass | see above |
| Tests not weakened | pass | helper parameterised; one assertion added; none removed |
| BASE-3 | pass | 9 new tests, one per route |
| BASE-20 | pass | handle_diff_key's swapped local/arm removed; no dead code |
| BASE-16 | pass | `prev_focus` expression as terminal::focus_slot/has_focus; `changes.nothing` reused |
| COST-31 | pass | failure cases and new states listed with tests |
| D-UX4-16 / D-UX4-32 | pass | take_side_column/created untouched; H5 left as decided |
| USER-20 | pass | reviewer read only; developer ran one cargo check |

APPROVED FX2
