# Review X3 — Selection by focus + file icons (commit ea3f4894, team/x3)

Tools available: Read, Bash (git/grep only), Write (team files), Skill, SendMessage, SubagentHandback.

## Findings

[minor] crates/vr-ide/src/explorer_icon_tests.rs (`the_icon_takes_no_name_space_at_narrow_widths`) — dead binding
Scenario: `let (y, text) = row_of(..)` then `let _ = y;` — `y` is never used; no behaviour change.
Fix: bind `let (_, text)` and drop `let _ = y;`.

[minor] crates/vr-ide/src/ui/explorer.rs:184-209 — the `NonZeroU16::new(2).unwrap_or(MIN)` fallback is dead logic (2 is never zero); if it were taken it would silently draw a one-cell glyph.
Fix: a `const TWO: NonZeroU16 = NonZeroU16::new(2).unwrap()`-style const, or `NonZeroU16::MIN.saturating_add(1)`.

No blocker or major found.

## What was checked
- Icon in the chevron slot: drawn only when `icon(row,false)=="  "` and the row is not reading/missing/expandable. Folders (including compact chains), link, broken, loop and missing rows keep their marks. SSH and section header rows take the `ssh` branch and `continue` before the icon code, so they get no dot. Icon x = INDENT*depth, so file and folder names start at the same column at every depth. Guides are drawn after, at columns below the icon cell. The badge is positioned at the right edge from the unchanged text width, so the icon adds no width. The `x+1 < inner` guard keeps the 2-cell glyph inside the panel at narrow widths.
- `in_window()`: reads the same atomic that `use_true_color()` sets in main.rs (window path, before the first draw) and that `use_terminal_depth()` clears (window failed, TUI fallback). It defaults to false, so `--tui` gives dots even when `COLORTERM=truecolor`. Window and TUI share one code path; only the symbol and `ForcedWidth(2)` differ.
- Setting: `ExplorerIcons` is `#[serde(rename_all="lowercase")]`, default Auto, in `Settings`, in settings.toml and exported. The test covers default, the three words, and rejection of an unknown word.
- Focus: `focused = app.focus == Focus::Explorer`. Editor, FindBar, Search, Palette, Terminal and Changes all give the grey; the explorer gives the accent. The welcome screen has no explorer rows. The test covers explorer vs editor.
- Contrast: icon tones are fitted 3:1 on panel, editor, selection, accent and grey, in both depths; a test asserts it and that at least 6 distinct tones exist. Dim, warning, git ok/error tints were also refitted on the grey. Names keep the text colour and kind dim; icon tone is fixed on the selected row.
- Changed test expectations: (1) the git narrow test adds `'●'` to the trim set. The name `ten_chars1` cannot start with it, and the badge assertion is unchanged, so this is not weakened. (2) The tree-guides test expects `│ │ ● App.java`, which is the intended new layout. (3) The offline test moves the unfocused cursor row from `selection` to `list_idle`, which is the intended REQ 6 change. The comment is updated to match.
- GOLDEN-1: all 131 snap entries scripted. The 180 changed line pairs are each a `-` line equal to the matching `+` line with one space replaced by `●`. No other line changed, and no non-file row changed.
- USER-13 pass (colour, icon and focus are decided by code). USER-21: no other project, customer, host or account is named in docs, comments or tests. USER-25: docs are plain, one line per feature, with no decision IDs. The only jargon is "Nerd Font", which the user needs to know about. Design taste: dim or desaturated tones, accent only on the focused row. Pass.
- Not verified: how the glyphs look in a real window (no display; the developer says so too). X4's two-cell path and the `ForcedWidth` assertion cover it statically.

## Files read
git show ea3f4894 (source, tests, docs); crates/vr-ide/src/ui/explorer.rs (render, icon, git_tint); crates/vr-ide/src/commands/explorer.rs (Row, ssh_row, expandable); crates/vr-ide/src/theme.rs (DepthSource); crates/vr-ide/src/main.rs (window/TUI depth); crates/vr-ide/src/app.rs (Focus); 04_dev_X3.md.

## Rule check
| Rule | Result | Evidence |
|---|---|---|
| REQ 6 | pass | list_selected when the explorer is focused, list_idle (grey) otherwise; the test covers both |
| REQ 8 | pass | glyph in the window, `●` in `--tui` unless "glyphs"; 6 tones; names keep the text colour; folders keep their chevrons |
| GOLDEN-1 | pass | 180 line pairs scripted; each is one space replaced by `●` on a file row |
| REAL contrast | pass | the tone test covers panel, editor, selection, accent and grey in both depths |
| USER-13 | pass | the decision is made in code |
| USER-21 | pass | no names of other projects or hosts |
| USER-25 | pass | docs are plain |
| design_taste | pass | desaturated tones, grey chrome when idle |

APPROVED X3

## Re-check QP1 (commit ebe70b7f)
- Minor 1 fixed: `y` binding and `let _ = y;` removed; nothing else in that test changed.
- Minor 2 fixed: `ICON_CELLS` const replaces the dead fallback. It is a const `NonZeroU16::new(2).unwrap()`. Cosmetic note only: the const sits between two `use` lines in ui/explorer.rs.
- font.rs `FontSet::icon`: the box is narrowed by one cell only when `box_width > cell`. A one-cell icon has `box_width == cell`, so it takes the old path and `full_width == box_width`; its sizing, centring and crop are unchanged. A two-cell icon is sized to width minus one cell, centred in the full two cells (`dx` and `crop` use `full_width`). This is still the single `icon` function reached from `glyph_in`, with no second drawing path.
- Test `a_two_cell_icon_leaves_a_gap_before_the_name`: it runs over every icon in `icons::ALL` and every icon set. It asserts that ink ends at or before 3w/2+1, starts at or after w/2-1, and keeps at least 75% of the one-cell ink width. The old behaviour scaled the ink to the full 2w, so it would fail on the old code. The bounds are tight enough to catch a regression.
- Nothing beyond the findings changed: three files, no snapshot changes.

| Rule | Result | Evidence |
|---|---|---|
| Findings 1 and 2 fixed | pass | diff of explorer_icon_tests.rs and ui/explorer.rs |
| One-cell icons unchanged | pass | `box_width > cell` guard; `full_width == box_width` |
| No second drawing path | pass | single `icon()` |
| Regression test | pass | fails on the pre-change full-width scaling |
| Scope | pass | 3 files, no snapshots |

APPROVED X3
