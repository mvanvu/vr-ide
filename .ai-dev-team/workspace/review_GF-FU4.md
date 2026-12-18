# Review GF-FU4 — find chords open a drawn find box over an editor with no rows (fa9dde23, base 86a7523a)

Tools available: Read, Bash (read-only git/grep), Write (team workspace only), Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/app.rs:1694-1704 (with commands/terminal.rs:2422-2430) — with the default keymap, Ctrl+F / Ctrl+R go to a hidden editor-strip terminal
Scenario: the editor area shows an editor-strip terminal, for example an SSH session (`editor_term` is Some). The bottom panel is shown with a local shell, in a short, narrow window or pane (editor column under 8 rows and under 60 columns, or the panel set to the bottom). `place_terminal` gives the panel every editor row, so `layout.editor` is empty. The focus is `Editor`. The user presses Ctrl+R. `opens_drawn_find_box` is true: focus is Editor, `part_drawn(FindBar)` is true (below = 2), and Ctrl+R is `find.replace_open` in `[editor]`. So `input_to_drawn_part` passes the key with the focus left on the undrawn editor. The rest of `route_key` runs, and `terminal::handle_key` comes before the keymap: focus Editor + `shown_editor` → `Slot::Editor`, and `[terminal]` binds neither Ctrl+F nor Ctrl+R. The key is written to the hidden SSH shell (it starts reverse-i-search there unseen) and no find box opens. Before this commit the key went to the drawn panel (stand-in). This breaks D-UX4-34 and EASE-4 in default config. The exception assumes "the key opens that box", which is false while the editor area shows a terminal.
Fix: in `opens_drawn_find_box`, also require `commands::terminal::shown_editor(self).is_none()`. A better fix, which also closes the next finding: when the exception fires, run the bound command in `route_key` and return (`self.run_command(cmd, CmdArgs::None)`), so that no dialog, diff, built-in or terminal handler sees the key. Keep `!self.modal_open()` in the predicate so an open dialog stays modal. Test: an editor-strip terminal plus the panel with a tab at 40x6, focus Editor, Ctrl+R → the strip terminal got no bytes, and the key went to the stand-in (or was dropped).

[major] crates/vr-ide/src/app.rs:1531 → 1615-1620 — a user binding of find.open / find.replace_open to a key the editor handles itself edits the hidden file
Scenario: the user's keymap has `[editor] "enter" = "find.open"`. The same happens with `"tab"`, `"backspace"`, `"pagedown"` or `"ctrl+home"`, or with plain `"r"`/`"k"` while a diff tab is shown. At 40x4 with the panel over the editor area, Enter passes `opens_drawn_find_box` (the keymap lookup matches). Routing then reaches `commands::edit::handle_builtin_key` before the keymap, which inserts a newline into the unseen document. On a diff tab, `changes::handle_diff_key` would Revert or Keep a file unseen. The developer's self-review says "a user rebinding find.open is honoured", but the key is only *let through*: it is not run as find.open. Reachability: such a binding does nothing in a drawn editor, because the built-in wins. So only a user config reaches this case, but it is an unseen text change, which is what D-UX4-34 forbids.
Fix: the same as finding 1. Run the looked-up `find.open` / `find.replace_open` directly and return, instead of passing the raw key through the router. Test: bind `enter` to `find.open` in the test keymap, 40x4 with the panel, Enter → text unchanged and the box open.

## Checked, no finding
- Paste: `handle_paste` passes `None`, so a paste never takes the exception (mutation 2 proves it).
- Focus and `unseen_focus`: the exception sets no record. `open_bar` moves the focus to `FindBar`. Esc → `close_box` gives it back to `Editor`, and the next key goes to the stand-in or is dropped. A stand-in that already holds the keys keeps Ctrl+F, because `restore_unseen_focus` runs first and the focus is not `Editor`.
- Keymap context: `command_for_in(Context::Editor, …)` matches the final lookup (`Focus::Editor.context()` is `Editor`, with the Global fallback).
- Full screen: an editor-strip terminal in full screen makes `part_drawn(Editor)` true, so the exception is never consulted. A full-screen frame makes `full_frame` true for both.
- Side column: `explorer_width` ≤ width/2, so the editor column is never 0 wide. A panel on the right sets `terminal_sep`, so `below` = 0 and the exception stays off.
- 40x3: the box would get no row, so `part_drawn(FindBar)` is false and the key is dropped (new test plus mutation 1).
- Red and green: red.log shows the gate failure at find_tests.rs:834 (find_bar h0). green.log shows 124 related passed. mut1.log and mut2.log are red at :872 and :863.

## Files read
fa9dde23 diff (app.rs, find_tests.rs); app.rs 1480-1800 (route_key, part_drawn, input_to_drawn_part, stand_in, restore_unseen_focus); commands/find.rs 30-200, 339-370, 504-528, 731-791; commands/edit.rs 227-272; commands/terminal.rs 847-867, 2226-2237, 2404-2480; commands/welcome_ws.rs 393-423; changes.rs 1823-1835; ui/layout.rs 50-55, 96-135; vr-config keymap.rs 1-200, defaults/keymap.toml 95-175; find_tests.rs 805-875; 04_dev_GF-FU4.md; review_FU4.md; qa-artifacts/GF-FU4 red/green/mut1/mut2 logs.

## Rule check GF-FU4
| Rule | Status | Evidence |
|---|---|---|
| EASE-4 an undrawn part gets no keys; a hidden part is not acted on unseen | fail | finding 1 (hidden strip terminal gets Ctrl+F/Ctrl+R, default keymap); finding 2 (built-in edit through a rebound find chord) |
| D-UX4-34 keys never go to a part with no cells | fail | findings 1 and 2; text keys, Enter and paste for a plain file editor are blocked (new test) |
| D-UX4-34 pastes never to a part with no cells | pass | `input_to_drawn_part(None)` app.rs:1811; mutation 2 |
| BASE-37 failure reproduced, now green | pass | red.log find_tests.rs:834; green.log 124 passed |
| Tests: new test red without the fix | pass | mut1.log :872, mut2.log :863; the strip-terminal and rebinding cases are untested (findings 1–2) |
| No test weakened | pass | the gate test's assertions are unchanged; find_tests.rs has additions only |

CHANGES_REQUESTED

---

# Re-check GF-FU4 round 3 (dd2feadb)

## Earlier findings
- F1 (hidden strip terminal got Ctrl+F/Ctrl+R): closed. `find_box_command` returns `None` while `terminal::shown_editor` is Some, so the key takes the stand-in path. Test `a_find_chord_reaches_no_strip_terminal_under_the_panel` was red on fa9dde23 at :920 (`^R` echoed) and is green now. Mutation 3 is red at :924.
- F2 (rebound find chord ran the editor's built-in): closed. The command runs at the gate through `run_command`, and `input_to_drawn_part` returns false, so `route_key` stops: the diff keys, the built-ins, the welcome list and the terminal never see the key. Test `a_key_rebound_to_the_find_box_edits_no_hidden_file` was red at :936 and is green now. At 40x3 nothing opens.
- Nothing new from the fix:
  - The predicate is a pure read. `restore_unseen_focus` still runs first.
  - `run_command` clears `unseen_focus`, runs the place guard and syncs, the same as the keymap path.
  - Paste still passes `None`.
  - The modal and rename guards keep a dialog's or a rename field's keys (mutations 1 and 2 are red at :968 and :985).
  - The `Context::Editor` lookup equals `Focus::Editor.context()`.
  - `legacy_toggle`: NUL is the keymap's either way.

## The developer's two points
(a) Esc bound by the user to the find box while a notice shows: **not a finding**. It needs a user binding of plain Esc in `[editor]`. The box that opens is drawn, the notice stays drawn and can be dismissed, and nothing hidden is acted on. In a drawn editor, routing would dismiss the notice first. That difference is cosmetic.

(b) A hidden replace field takes keys typed in a burst between frames: **a finding, minor, outside this diff**.
[minor] crates/vr-ide/src/commands/find.rs:356 with ui/find_bar.rs:135 — the replace field with no row gets the cursor until the next frame
Scenario: the box gets 1 row (40x4 with the panel, or 40x4 without it: editor column 2 rows). The query already has text. Ctrl+R followed by typed keys in the same input batch makes `open_bar` set `Field::Replace`. The following keys go into `find.replace`, which has no cells, until `find_bar::render` moves the cursor back. The text left in the field shows up later when the window grows. An Enter in the batch only asks Replace One / All / Cancel in a drawn dialog, so no file changes unseen. The draw-time guard D275 predates this task and applies without the panel too.
Fix (about 5 lines + 1 test): apply the same rule at key time. In `open_bar` and in the `Tab` branch of `find::handle_key`, choose or move to `Field::Replace` only when the last frame gave the box 2 rows or more. The project box needs the same check for `search::Field::Replace`. Test: 40x4, query "foo", then `ctrl+r` and `typ("ZZ")` with no draw in between → `find.replace` is empty and the query is "fooZZ". This belongs on the board as a follow-up and does not block GF-FU4.

## Files read (round 3)
dd2feadb diff (app.rs, find_tests.rs); app.rs gate 1674-1720 (this commit); ui/find_bar.rs 120-150; 04_dev_GF-FU4.md `## Round 3`; qa-artifacts/GF-FU4 r3-red, r3-green, r3-mut1..3 logs.

## Rule check GF-FU4 (R3)
| Rule | Status | Evidence |
|---|---|---|
| F1 closed (strip terminal gets no find chord) | pass | `shown_editor` guard; strip test red→green; mutation 3 |
| F2 closed (rebound chord edits no hidden file) | pass | command run at the gate, key stops; rebind test red→green |
| EASE-4 an undrawn part gets no keys; a hidden part is not acted on unseen | pass | in this diff: the gate runs only find.open / find.replace_open, and only while the box is drawn. The out-of-scope hidden-replace-field burst is filed as minor (b) |
| D-UX4-34 keys and paste never go to a part with no cells | pass | every other key takes the stand-in or is dropped; paste passes `None` |
| D-UX4-34 modal and rename keep their keys | pass | `modal_open`, `rename_field` guards; mutations 1–2 red |
| BASE-37 failure reproduced, now green | pass | r3-red.log :920 / :936 → r3-green.log 5 passed |
| Tests: new tests red without the fix | pass | 2 red on fa9dde23; guard test red under 2 mutations |
| No test weakened | pass | find_tests.rs has additions only; the gate and round-2 assertions are unchanged |

APPROVED
