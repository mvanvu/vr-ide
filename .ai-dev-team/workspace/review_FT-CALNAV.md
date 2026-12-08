# Review FT-CALNAV (a6045dd on 6995be0, team/ws2-calnav) — code + design QA

Tools available: Read, Bash (read-only use), Write (this file only), Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/commands/calendar.rs:142 + :154 + :200 — the month picker can be opened where it is not drawn, and the hidden picker then takes the next click or Esc
Scenario: with a file open, or with a welcome screen too small for the card (and for the strip's picker part, which leaves from the bottom), "Calendar: Choose Month…" from the palette sets `cal_view.picker` and nothing visible happens. Back on the welcome screen, the user's first click (for example on Add workspace or a recent workspace) goes to `click_outside`, which closes the hidden picker and drops the click. Esc behaves the same and so does not dismiss a notice. When files are closed later, the picker appears open with nothing having asked for it. prev/next/today have the same "nothing happens" result while a file is open.
Fix: let code decide from what was drawn. `click_outside` and `escape` act only when a `WelcomeHit::Cal(CalHit::Picker)` target is in `app.welcome_hits` (that is, the picker is on screen); otherwise close the picker quietly and let the click or Esc go on as usual. In `choose_month` (and the steps), when `!app.docs.is_empty()` or no calendar target was drawn, either do not open it and show an info notice ("the calendar is on the welcome screen"), or close the picker when the welcome screen goes away. Add a test: open the picker through the command at a height where the card is not drawn, click Add workspace, and check that it ran.

[minor] crates/vr-ide/src/ui/welcome_calendar.rs:1096-1102 (`meets`) — when today and the picked day touch, the picked square's fill does not reach the line they share
Scenario: today is 8 Dec and the picked day is 9 Dec (or 15 Dec, directly below). The shared `│`/`─` and the junctions carry only today's colour (`find` takes the first match). `fill_toward` paints the half toward today and leaves the half toward the picked square as page background, so the picked square shows a half-cell gap on that side and is full on the others.
Fix: the hint can carry only one colour. Either let the picked square win on lines it shares with today (today's gap then moves to that side), or accept the gap. A real fix would need a second hint channel (for example a meet colour per side). The user decides the cost.

[minor] crates/vr-ide/src/ui/welcome.rs:44 — in `--tui` today's fill still stops half a cell short of its lines
Scenario: the user asked for today's fill to reach the square's border. In a terminal (`cell_px == (0,0)`) no hint is sent, and the terminal draws `│`/`─` centred on a page-background cell, so the half-cell gap stays. The developer's notes call this a known limit, and it is filed here so the user can decide.
Fix options: (a) accept the gap in the TUI only (no cost); (b) give the line cells around the square today's background (the fill then crosses the line onto the neighbours' half cells; small change, looks heavier); (c) draw the TUI line cells next to today with half blocks `▐`/`▌`/`▄`/`▀` in the fill colour instead of thin lines (the border then looks thicker around today; about 30 lines in `bordered_grid`).

[minor] crates/vr-ide/src/ui/welcome_calendar.rs:640 (`title_line`) — design QA: the month label is a control drawn in the dim static style
Scenario: nothing shows that "Tháng 12 · 2026" opens the picker (there is no hover state, and it has the same dim tone as non-interactive text), whereas `‹ ›` use the head colour. This makes the picker hard to discover (EASE).
Fix: draw the label in `p.head` (or underline it on hover), keeping the dim colour only for the non-clickable form. The cost is one style plus the snapshot colours.

## Checked, no finding
- Terminal panes and SGR 58: vr-term's `Cell` has no underline colour. `snapshot.rs` maps only the underline flag, and `terminal_view::style_with` never sets `underline_color`, so program output cannot produce a meet colour. Across vr-ide, `underline_color` is set only in `welcome_calendar.rs:1101`. Ratatui resets buffer cells every frame, and the overlays (palette, dialog, menus, pickers) render `Clear` first, so no stale hint is left behind. Links set `UNDERLINED` and are therefore excluded by `meet_color`. The hint is only emitted when `cell_px != (0,0)` (set only by `window_frontend.rs:418`), so crossterm never sends SGR 58.
- Renderer: `fill_toward` gives the halves and quarters the correct geometry (odd sizes go to the right and bottom half); the glyph is drawn on top; nothing is filled when a cursor is drawn. `repaint_meeting_neighbours` fixes a line that was put before its neighbour in the same frame and marks overlays damaged. Per put it does at most 3·(w+2)−w slot checks plus a 1–2 char symbol test, so the cost is negligible even under heavy terminal output. The full-redraw path reads neighbours that are already stored.
- Month arithmetic: `month_index`/`month_at` use euclidean division; the range comes from `YEAR_RANGE` (1800-01..2199-12); day numbers are cut to the month length (including leap years); the ends refuse the step and show the range notice. Midnight rule: a day picked in the month that was current when it was picked goes back to today; a day in another month stays.
- Title row: widths are counted with `text_width`, the narrowing order is today control → arrows → label → title only, and the en/vi targets are asserted exactly. Hits are first-match, and the picker's catch-all target comes after its arrows and months.
- Picker: Esc is taken before a notice is dismissed (only when the welcome screen is showing and the editor has focus); a click off the card closes the picker without passing the click through (checked before the `match`); the label toggles; blank picker cells keep it open.
- Commands: four commands with literal `cmd.calendar.*` keys in en and vi, `place_table` `Any` rows, no default keys (asserted), so no keymap collision. Docs (commands.md, keymap.md, README) match the behaviour.
- Sunday pink: `sunday_only` is bounded by `has` (`c >= 7` → false), so the right edge and junction cannot count the next week's Monday; the Sat|Sun line is `sep`. Design note for the D-WS2-24/20 confirm: Sunday's square is now pink on three sides only (its left line is shared with Saturday). This follows the user's words literally.
- Tests would fail on master: the pixel test (no fill before), the meet-colour cell count, Sunday-only lines, the CalView/title/picker/mouse/command tests (the APIs did not exist).
- Not this review's job: about 81 text snapshots are expected to change (`‹ ›`) and have not been accepted. The batch gate must review and accept them.

## Files read
| File | Status |
|---|---|
| README.md | read |
| crates/vr-ide/src/app.rs | read |
| crates/vr-ide/src/commands/calendar.rs | read |
| crates/vr-ide/src/commands/mod.rs | read |
| crates/vr-ide/src/commands/registry.rs | read |
| crates/vr-ide/src/i18n/en.toml | read |
| crates/vr-ide/src/i18n/vi.toml | read |
| crates/vr-ide/src/place_table.rs | read |
| crates/vr-ide/src/ui/tests/welcome_tests.rs | read |
| crates/vr-ide/src/ui/welcome.rs | read |
| crates/vr-ide/src/ui/welcome_calendar.rs | read |
| crates/vr-window/src/backend.rs | read |
| crates/vr-window/src/backend/tests.rs | read |
| docs/commands.md | read |
| docs/keymap.md | read |

## Rule check FT-CALNAV
| Rule | Result | Note |
|---|---|---|
| BASE-1/3 scope | pass | calendar plus the leader's 13:51 addition only |
| BASE-16 reuse | pass | YEAR_RANGE, days_in_month, the welcome_hits path, center; no duplicates |
| BASE-10 / USER-20 | pass | one queued cargo check (exit 0) in the notes; tests left to the gate |
| USER-13 code decides | fail | the picker's open/close does not follow whether it is drawn (finding 1) |
| Rule compliance section | pass | present in the notes |

CHANGES_REQUESTED
FINDINGS 4 (major 1, minor 3)

## Re-check fix round 1 (20021e9 on a6045dd)

Earlier findings:
- #1 (major, hidden picker took the click or Esc): fixed for the cases filed. `click_outside` and `escape` now pass the click or Esc on when `picker_drawn` is false. The commands go through `card_or_notice`. `docs.is_empty()` guards against stale targets while a file is open. `sync_picker` closes a picker that was not drawn. The tests cover 40x12 (no card), a file open, and the vi notice, and they would fail on a6045dd.
- #2 (minor, label style): fixed; the label is `p.head`, asserted in the unit test and in the w1 style test.
- #3 and #4: accepted by the leader (D-WS2-26).
- `sync_picker` does not close a picker the user just opened while the palette, a dialog or the explorer menu is on top. The welcome screen still renders under those overlays and pushes its targets, so `picker_drawn` stays true.
- Notices: `welcome.cal_hidden` is a literal key in both en and vi.

New findings:

[major] crates/vr-ide/src/ui/welcome_calendar.rs:2240-2252 (`strip`) + crates/vr-ide/src/commands/calendar.rs:176 (`sync_picker`) — in a short week strip the month label is a control that does nothing
Scenario: the strip always draws the title row, with its `Label` target, now styled as a control. The picker part (year row plus 3 rows of months) is one of the parts that leave from the bottom, so it is dropped whenever the rows under the title cannot hold head + date forms + 4 rows (a short right column, for example 80x20, or any height where the 3-row week fits but the 4-row picker does not). Clicking the label then opens the picker, the next frame does not draw it, and `sync_picker` closes it. The click silently does nothing, and "Calendar: Choose Month…" does the same with no notice because `card_drawn` is true. The fix notes say "a label click is never undone by it"; that is not true for the strip.
Fix (code decides): in `strip`, build the title row with the `Label` target (and the label in the control style) only when the picker part fits the rows (`head + forms + 4 <= rows`); otherwise draw the label in `p.dim` with no target. Alternatively, while the picker is open let the picker part take the place of the date forms so it always fits under the title. Make `choose_month` show `welcome.cal_hidden` (or a "too small" notice) when no picker can be drawn, for example by checking the size the frame recorded. Add a test at a strip height where the week fits and the picker does not: either no `Label` target, or the click opens a picker that is drawn.

[minor] crates/vr-ide/src/ui/mod.rs:53-65 + crates/vr-ide/src/ui/editor_view.rs:241-250 — `welcome_hits` goes stale in frames that do not draw the welcome screen, or draw it covered
Scenario: in full-screen terminal mode (F11 or an SSH login), `draw_frame` returns before `editor_view::render`. The palette still opens there, and "Calendar: Next Month" or "Choose Month…" finds the last welcome frame's targets (`docs` is empty), so it changes a calendar nobody sees and shows no notice. `sync_picker` does not run either, so after leaving full screen the picker is already open. With Disk Cleanup open over the welcome screen, the welcome screen still renders underneath and pushes its targets, so the same commands act behind the cleanup view. The editor area at width 0 also returns before the welcome render. No click or Esc is taken in these cases (full screen does not route to the welcome branch, and cleanup handles mouse and keys first), so this is minor.
Fix: clear `app.welcome_hits` at the start of `draw_frame`, and skip pushing them (or clear them) when `cleanup::shown`. Call `sync_picker` once at the end of `draw_frame` instead of in `editor_view`, so every frame decides from what was actually drawn.

### Files read (round 1)
crates/vr-ide/src/commands/calendar.rs, crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/vi.toml, crates/vr-ide/src/ui/editor_view.rs, crates/vr-ide/src/ui/tests/welcome_tests.rs, crates/vr-ide/src/ui/welcome_calendar.rs, docs/commands.md — read (plus ui/mod.rs `draw_frame` and `strip` to follow the callers).

### Rule check FT-CALNAV (round 1)
| Rule | Result | Note |
|---|---|---|
| USER-13 code decides | fail | the strip offers a label whose picker code knows cannot be drawn (new major) |
| BASE-16 reuse | pass | uses the existing hit list, `app.info`, `t` |
| BASE-10 / USER-20 | pass | one queued cargo check, exit 0, in the notes |

CHANGES_REQUESTED
FINDINGS 2 (major 1, minor 1)

## Re-check fix round 2 (98bad67 on 20021e9)

- Round-1 major (strip label with no picker behind it): fixed.
  - `strip_picker_fits` checks the picker part's 4 rows against `1 + part.len() <= rows` under the one-row head. That head is the smallest the strip draws; when it is empty, nothing is drawn, the title included. While the picker is open it now comes first under the head, ahead of the date forms. So whenever the label is a control, the picker is drawn under it.
  - `title_line(.., picker: false)` draws the month as plain `p.dim` with no target.
  - `choose_month` now needs a drawn `Label` target, so it gives `welcome.cal_hidden` wherever the label is not a control (strip with no room, a title narrowed to the word alone).
  - The card's page always passes `true`, which is right because the picker takes exactly the grid's rows.
- Round-1 minor (stale `welcome_hits`): fixed. `draw_frame` clears them before `draw_layers` and calls `sync_picker` once after it, so the full-screen early return and the zero-size editor area are covered too. Disk Cleanup clears the targets of the welcome screen under it. Overlays drawn on top (palette, dialog, menus) still leave the welcome targets in place, so a picker opened from the palette is not closed. The only render entry is `render_with` → `draw_frame`.
- New tests:
  - unit `the_strip_label_is_a_control_only_where_its_picker_is_drawn`: label iff picker drawn, at heights 3..30, and a plain-label height must exist.
  - `the_strip_label_opens_a_drawn_picker_or_is_no_control`: 80x12..24 by mouse, plus the command notice.
  - `the_full_screen_terminal_leaves_the_calendar_commands_a_notice_only`: empty hits, the picker closed, four notices.
  - All three would fail on 20021e9: there the label is always a target, and the hits are stale in full screen.
- Docs: the added sentence in commands.md matches the behaviour.

Files read (round 2): crates/vr-ide/src/commands/calendar.rs, crates/vr-ide/src/ui/editor_view.rs, crates/vr-ide/src/ui/mod.rs, crates/vr-ide/src/ui/tests/welcome_tests.rs, crates/vr-ide/src/ui/welcome_calendar.rs, docs/commands.md — read.

### Rule check FT-CALNAV (round 2)
| Rule | Result | Note |
|---|---|---|
| USER-13 code decides | pass | label control, picker and notices are decided from what the frame drew |
| BASE-16 reuse | pass | `picker_rows`, the hit list and `app.info` are reused |

APPROVED
FINDINGS 0
