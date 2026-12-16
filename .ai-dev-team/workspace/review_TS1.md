# Review TS1 (branch team/ts1, 4442c82c on 95e8819b)

## Findings
[minor] crates/vr-ide/src/commands/terminal.rs:3008 (copy_selection) + crates/vr-term/src/terminal.rs selection_text — a triple click copies the line with its trailing newline
Scenario: triple click a shell command line, middle-click or ctrl+shift+v into a shell without bracketed paste -> the command runs at once. Decision D?(TS1) records it as intended (alacritty behaviour), so this only needs the user's confirmation.
Fix: if unwanted, trim one trailing '\n' from a Line selection's text in `Terminal::selection_text` when kind is Line (the kind must be kept, e.g. check `selection.ty`).

[minor] crates/vr-term/src/terminal.rs select_start/select_to — mapping uses the emulator's display offset at call time, not the last snapshot the user saw
Scenario: output arrives between the last frame and the press/drag; at the bottom, the press lands one row off in that instant. `grid_mouse` calls `tab.refresh()` first, so the window is microseconds wide; no fix needed unless seen in practice.

## Checked, no defect
- View/grid mapping: `view_point` line = row - display_offset; `selection_span` row = line + offset, clipped at the view edges, widened over wide halves. vr-term test `selection_follows_its_text_when_output_scrolls` pins no off-by-one with scrollback.
- Simple/word/line, wrapped line without newline, wide cells whole, survives output: vr-term/tests/selection.rs (5 tests; red proof in notes).
- Alternate screen: alacritty drops the selection on a screen swap; the kept screen of an exited program is refused through `composed` and `alt::fit` sets `selection: None`.
- D-UX4-3 routing in `grid_mouse`: reporting && !shift -> program (captured); shift or no reporting -> select; the release of a shift drag is not captured, so it ends the selection. Reporting is off while scrolled back (`tab.scroll == 0`), a plain drag then selects (kept behaviour).
- Copy on release: CLIPBOARD then PRIMARY (arboard SetExtLinux); a one-cell click copies nothing and keeps the clipboard.
- Race with the output thread: every access goes through `self.term()` lock; no selection state is held outside the emulator.
- USER-22: grep on the branch finds no `selected_text` of the terminal, `Selection` struct, `frozen`, `sel_slot`, `selection_for`, `refresh_holds_view`, slid/hover text in crates, docs or README. Remaining hits are editor-buffer `selection()` and vr-term's own alt-screen "frozen" field.
- USER-25: docs/usage.md terminal lines match the behaviour (drag, release copies and middle-click, double/triple click, shift+drag). No other doc names terminal selection.
- Test oracles: `a_window_drag_selects_and_copies_while_a_shell_streams` — checking the selected text (equal before and after output, clipboard and primary equal it) still catches a selection that drifts or is lost; the on-screen place is covered by the vr-term test. The focus-loss part now asserts `!selecting()`, which catches a drag that stays open. links_tests: the three tests still assert that a ctrl+click on a link starts no selection (`selecting()` false after Down), that a plain press starts one, and that a one-cell click leaves the clipboard while a drag copies (now with a real emulator behind the tab).
- Reuse: `DOUBLE_CLICK` and alacritty's Selection reused.

## Rule check
| rule | result | evidence |
|---|---|---|
| Selection correctness (simple/word/line, scrollback, wrap, wide, output) | pass | vr-term/tests/selection.rs, snapshot.rs selection_span |
| View-to-grid mapping with display offset | pass | terminal.rs view_point, snapshot.rs row() |
| D-UX4-3 mouse routing | pass | commands/terminal.rs grid_mouse; terminal_tests a_plain_drag_in_a_mouse_program..., shift_drag_selects_... |
| Copy-on-select CLIPBOARD + PRIMARY | pass | copy_selection, clipboard.rs set_primary, window test asserts clip.primary() |
| USER-22 no leftovers | pass | git grep on team/ts1, zero hits |
| USER-25 docs/usage.md | pass | lines 127-133 |
| Test-oracle integrity | pass | see above |
| BASE-16 reuse | pass | DOUBLE_CLICK, alacritty Selection, arboard |

APPROVED TS1
