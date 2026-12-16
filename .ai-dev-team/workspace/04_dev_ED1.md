# ED1 — word occurrences, matching bracket, active indent guide

Worktree `/home/vu-dev/DEV/vr-ide/.worktrees/ed1` (branch `team/ed1` from `team/ux4`).

## What was built
- `ui/editor_marks.rs`: pure finders `word_at`, `word_ranges`, `matching_bracket`, `indent_cols`, `current_block`.
- `ui/editor_view.rs`: draws the three marks from those finders.
- Theme tokens (`theme.rs`, `theme/palette.rs`): `word_match` (bg `#2b3039`, idx 236), `bracket_match` (reversed dim cell: bg dim `#9aa1ab`, fg editor bg), `indent_guide` (`#6f7681`), `indent_guide_active` (dim `#9aa1ab`, one step brighter).
- Contrast floors added to `theme::tests` (both depths): text on word bg 4.5, syntax on word bg 3.0, bracket text 4.5 and box vs editor 3.0, guide vs editor 3.0, active guide 4.5.

## Behaviour and limits (stated)
- Word: identifier chars (alphanumeric, `_`), cursor on or right after the word, lone caret only (no selection, no extra cursors). Only visible rows are scanned. Words over 128 chars and lines over 2000 chars are skipped. The cursor's own word is not tinted. Priority: selection > find match > word.
- Bracket: `()[]{}` on or just before the cursor, same kind counted, scan capped at 100000 chars. The syntax layer only gives spans for visible rows, so brackets inside strings and comments are counted like others (limit). The window and `--tui` draw the same buffer, so both use the reversed dim cell; a thin outline is not possible on a cell grid.
- Guides: the editor drew none. A `│` is drawn only in a blank cell of the leading whitespace at indent stops (tab width is the unit, col 0 included), never over text, so no space is spent. Blank and very long lines get none. The block holding the cursor (the opener's own block when the next code line is deeper, else the block the line sits in; followed up to 2000 lines each way, blank lines continue it) gets the brighter guide.
- Wide/CJK and tabs: highlights are per grapheme cell; a tab shows the guide on its first cell only.

D? (ED1): guides appear on every indented line, so snapshots with indented text changed (list below) — a guide cannot exist without changing those. Language snapshot tests are unchanged (their text map reads source cells); their colour assertion now accepts guide cells and the bracket cell.

## Files changed
See `## Files`.

## Tests added
- `ui::editor_marks::tests`: `word_under_or_before_the_cursor`, `occurrences_are_whole_words`, `matching_bracket_pairs_nested_and_adjacent`, `indent_counts_tabs_to_stops_and_skips_blank_lines`, `block_of_the_cursor_line`.
- `ui::tests::editor_marks_tests`: `other_whole_word_occurrences_get_a_background_but_not_the_cursor_word`, `no_word_background_with_a_selection_or_several_cursors`, `wide_chars_and_tabs_keep_the_highlight_on_their_cells`, `the_bracket_beside_the_cursor_and_its_partner_are_boxed`, `indent_guides_mark_stops_and_the_current_block_is_brighter`.
- Updated: `language_snapshot_tests` colour assertion; theme contrast pairs.

## Red proof
With the occurrence flag forced false (copy in `$TEAM_WS/qa-artifacts/ED1/editor_view.rs.orig`, restored, `cmp` identical): `other_whole_word_occurrences...` and `wide_chars_and_tabs...` FAILED; restored, all pass.

## Snapshots changed (indented lines gain `│`; nothing else differs)
- `crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_file_with_selection_40x12.snap`
- `crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_file_with_selection_80x24.snap`
- `crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_wide_chars_40x12.snap`
- `crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_wide_chars_80x24.snap`

## Commands
- `cargo check --workspace --all-targets`: clean.
- `cargo test -p vr-ide --lib`: 1837 passed, 0 failed, 12 ignored.

## Self-review
- Per-frame cost: word scan is visible rows x chars (<=2000 per line); bracket scan <=100k chars; block scan <=4000 lines of indent reads. None grow with file size beyond those caps.
- Long lines (>16k) get no guide or word marks; wide chars cut by the view edge still draw blank cells.
- No edits to explorer.rs, welcome.rs, terminal files or theme/ansi.rs.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-14 | pass | cargo runs waited in foreground within limit, no polling loops |
| BASE-24 | pass | no git add/rm/stash/checkout used |
| BASE-38 | pass | rustfmt run only on the changed .rs files |
| BASE-51 | pass | mutation on copy in qa-artifacts/ED1, restored with cp and cmp |
| COST-5 | pass | nothing left running |
| COST-15 | pass | snapshots regenerated once, after code was final |
| REAL-1 | pass | marks follow real cursor state; tests editor_marks_tests |
| EASE-1 | pass | no new keys or controls; decorations follow the cursor |
| GOLDEN-1 | pass | finders unit tested incl. edge cases (unmatched, CJK, caps) |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | n-a | no key added |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | all finders are plain code |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | no such names added |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | n-a | nothing removed |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | n-a | no user docs touched |

n-a: BASE-1..BASE-13, BASE-15..BASE-23, BASE-25..BASE-37, BASE-39..BASE-50, BASE-52..BASE-54 (no dependency, commit or environment change; not exercised) · COST-1..COST-4, COST-6..COST-14, COST-16..COST-31 (no audit, no extra tooling) · REAL, EASE and GOLDEN rules other than those above (calm editor decoration, no new screen)

## Files
crates/vr-ide/src/language_snapshot_tests.rs
crates/vr-ide/src/theme.rs
crates/vr-ide/src/theme/palette.rs
crates/vr-ide/src/ui/editor_marks.rs
crates/vr-ide/src/ui/editor_view.rs
crates/vr-ide/src/ui/mod.rs
crates/vr-ide/src/ui/tests/editor_marks_tests.rs
crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_file_with_selection_40x12.snap
crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_file_with_selection_80x24.snap
crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_wide_chars_40x12.snap
crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_wide_chars_80x24.snap

DONE ED1

## Quick pass 1
Fixed review minors (1), (2), (5); (3) and (4) left as documented.
- (1) Blank lines inside a block now draw the guides of the next code line's indent (`marks::next_code_indent`, drawn after the cell walk in `editor_view.rs`); the active guide colour applies when the line is inside the current block. Test: `indent_guides_mark_stops_and_the_current_block_is_brighter` (blank line shows `│` at col 4, active colour).
- (2) `is_word_char` counts combining marks (Mn/Mc ranges: Latin/Cyrillic/Hebrew/Arabic/Devanagari/Thai marks and the combining-diacritics blocks). Tests: `combining_marks_keep_a_decomposed_word_whole` (NFD "tiếng"), `blank_line_follows_the_next_code_indent`.
- (5) No guide at column 0 (`c.col > 0`). Inactive guide is already at the 3.0:1 floor (`fit(GUIDE, bg, 3.0)`), left unchanged; active guide stays at 4.5:1 (`fit(DIM, bg, 4.5)`). Final ratios: inactive 3.0:1, active 4.5:1 (theme contrast tests at both depths pass).
- Snapshots changed (names): `vr_ide__ui__tests__render_file_with_selection_40x12`, `..._render_file_with_selection_80x24`, `..._render_wide_chars_40x12`, `..._render_wide_chars_80x24`; only the col-0 `│` removed (they match the pre-ED1 text again).
- Tests run: `editor_marks` filter 12 passed; `--lib ui:: theme language_snapshot editor` 190 passed, 0 failed (3 ignored, preexisting). Build dir `$TEAM_WS/qa-artifacts/ED1/`. Nothing left running.

### Files
crates/vr-ide/src/ui/editor_marks.rs
crates/vr-ide/src/ui/editor_view.rs
crates/vr-ide/src/ui/tests/editor_marks_tests.rs
crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_file_with_selection_40x12.snap
crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_file_with_selection_80x24.snap
crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_wide_chars_40x12.snap
crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_wide_chars_80x24.snap

DONE ED1

## Quick pass 2
- Blank-line guide scan: `marks::NextIndent` caches the answer of one `next_code_indent` scan for every following blank row up to the code line it found (a no-answer result is cached only when the file ends within reach), so a blank run costs one scan per frame. Test `a_blank_run_costs_one_scan` (500 blank rows, `scans == 1`).
- Selection test of a blank-line guide: `marks::char_at_col` maps the display column to the char offset (tabs expand to stops) before `selected(..)`. Test `blank_line_guides_follow_display_columns_inside_a_selection` (tab + space blank line: guide drawn unselected, skipped and selection-coloured when the space is selected).
- Tests: `--lib -- ui:: theme language_snapshot editor` 192 passed, 0 failed (3 ignored); no snapshot changed. Nothing left running.

### Files
crates/vr-ide/src/ui/editor_marks.rs
crates/vr-ide/src/ui/editor_view.rs
crates/vr-ide/src/ui/tests/editor_marks_tests.rs

DONE ED1
