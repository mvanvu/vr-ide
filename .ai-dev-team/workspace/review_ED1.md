# Review ED1 (team/ed1 db4a11e9)

## Findings
[minor] ui/editor_view.rs (guide draw) + editor_marks.rs current_block — guide is broken on blank lines
Scenario: a block with a blank line inside; the notes say "blank lines continue it", but `indent_cols` is None on a blank line so no guide is drawn there -> the guide shows a gap at every blank line (nvim indent guides run through).
Fix: for a blank line draw the guide at the stops below the indent of the next code line (or accept the gap and fix the note). Costs one extra lookup per blank visible row. Decision for the user.

[minor] ui/editor_marks.rs:11-60 is_word_char — decomposed (NFD) text splits words
Scenario: Vietnamese typed as base letter + combining mark (U+0301, U+0302): the marks are not `is_alphanumeric`, so "tiếng" is cut into pieces; occurrences tint partial words and a "word" can match inside another one.
Fix: treat chars of general category Mn/Mc as word chars (or step by grapheme with the existing grapheme helpers). Cost: small.

[minor] ui/editor_marks.rs:76 matching_bracket — brackets in strings/comments counted (developer's limit)
Scenario: `if c == '{' { ... }` : cursor on the block `{` pairs with the `}` of the next block (or none) because `'{'` is counted; the box lands on the wrong bracket.
Fix options: skip brackets whose syntax capture is string/comment (the visible rows already carry captures; costs a capture lookup per scanned char and is only exact for the visible range), or leave it. User decides.

[minor] ui/editor_view.rs (current_block call) — block scan runs every frame, even when no indent is visible: up to 2 x 2000 lines of `indent_cols` (each up to 512 chars). Bounded and cheap for normal files; no finding beyond noting it could be cached per (head_line, rope revision). No action required.

[minor] theme/palette.rs — active guide is DIM (4.5:1) and every indent stop gets a 3:1 guide, col 0 included. Brighter than the "accents only where they carry meaning" taste needs (floor is 3). Readability fine; only a taste call. Option: active guide at 3.5-4:1, no guide at col 0 (the gutter edge already separates). Not blocking.

No blocker or major found.

## Checks
- Cost: word scan limited to visible rows, lines <=2000, word <=128; bracket scan <=100k chars; block <=2x2000 lines; guide only in leading blanks with `lead` capped. No per-frame O(file).
- Word under cursor: on or right after the word, cursor's own word excluded by start offset, whole-word match by run of word chars, Unicode alphanumerics OK (except NFD above). Lone caret only; priority selection > find > word correct (`other` requires !sel && !found).
- Brackets: nested/adjacent covered by tests; same kind only; partner drawn only if visible.
- Wide/CJK, tabs: per-grapheme cells (`c.start`), tab guide on first cell only, clipped cells handled; test covers CJK + tab.
- GOLDEN-1: the 4 snapshots differ only by `│` at the first text cell of indented lines (2 lines in selection x2, 1 line in wide_chars x2), explained by D-UX4-13. language_snapshot_tests: exemption is narrow (guide only where the source cell is blank and the fg equals a guide token; bracket only where bg equals bracket bg and fg equals bracket fg); ordinary cells still assert the full colour. Not weakened.
- Contrast floors added at both depths: text on word bg 4.5, syntax 3.0 (same floor as find_match), bracket text 4.5, box 3.0, guide 3.0, active 4.5. Word bg is a subtle step above the editor surface.
- Design (snapshots only): the snapshots show guides at the text edge, calm and unobtrusive; reversed dim cell is acceptable on a cell grid.
- USER-21: no project/customer names in the diff.

## Files read
git diff team/ed1~1 team/ed1 (all 11 files), editor_marks.rs, editor_marks_tests.rs, 04_dev_ED1.md, decisions.md D-UX4-13.

## Rule check
| rule | result | evidence |
|---|---|---|
| Finder correctness/cost | pass (3 minors) | caps in editor_marks.rs; NFD, string brackets, blank-line gap filed |
| GOLDEN-1 | pass | 4 snapshots show only added `│`; test exemption limited to guide/bracket cells |
| design_taste (calm density) | pass (taste note) | guides 3:1 and dim, word bg subtle; active guide 4.5:1 noted |
| Contrast floors | pass | theme tests: text 4.5 on word bg, guides/bracket >=3 |
| USER-21 | pass | no names added |
| REAL/EASE | pass | decorations follow the real cursor, no new keys |

APPROVED ED1 (first pass; superseded by the re-check below)

## Re-check (067bbd9e, diff only)
- Minor 1 fixed: blank lines draw guides at the stops below the next code line's indent, active colour from the same `Block`; skipped when clipped or selected.
- Minor 2 fixed: explicit Mn/Mc ranges added to `is_word_char`; test covers NFD word, on-mark cursor and no partial match.
- Minor 5 fixed: no guide at column 0 (`c.col > 0`) on code and blank lines; colours unchanged (3.0 / 4.5 floors in tests).
- The 4 snapshots are back to their pre-ED1 text (GOLDEN-1 pass: no net snapshot change).
- Minors 3 and 4 stay as documented limits.

New finding:
[minor] ui/editor_view.rs (blank-line block) — `next_code_indent` is called for every visible blank row each frame, up to 2000 lines each. A screen over a long run of blank lines (about 50 rows x 2000 lines) costs ~100k `indent_cols` calls per frame. Bounded, normal files are far cheaper. Fix if wanted: reuse the previous row's answer while scrolling down a blank run (one scan per frame). Not blocking.
[minor] same block — `selected(line_start + col)` treats a display column as a char offset; on a whitespace-only line with tabs it can test the wrong char. Only effect: a guide skipped or drawn inside a selection on such a line.

No blocker or major.

APPROVED ED1 (superseded by Re-check 2)

## Re-check 2 (b96c4ff0, diff only)
- Blank-run cost fixed: `NextIndent` keeps the code-line index it found and answers every blank row before it without a scan; non-blank rows between runs make `line >= until`, so a new scan runs. `a_blank_run_costs_one_scan` asserts 1 scan over 500 blank rows. Residual: a blank run that reaches past 2000 lines before any code line (and not EOF) rescans per row (`until = 0`); pathological, no finding.
- Display column to char offset fixed: `char_at_col` handles tab widths; unit-tested.
- Would `blank_line_guides_follow_display_columns_inside_a_selection` fail on the old code? Yes, by trace: text "a {\n\t \n\t\tb\n", line 1 starts at char 4 (tab 4, space 5), selection 5..6 selects the space at display col 4. Old code tested `selected(line_start + 4)` = char 8, the second tab of line 2, which is outside 5..6, so the guide was drawn and `assert_ne!(.., "│")` fails. New code maps col 4 to char 5 and skips it. The test discriminates.

No new finding.

APPROVED ED1
