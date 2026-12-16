# Review TC1 (team/tc1 789fe8fd)

Tools available: Read, Bash (read-only), Write, Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-window/src/font.rs (box_junction_arms_line_up_with_the_lines, ("━","┣") removed) — heavy junction alignment is no longer checked at all
Scenario: the pair was added in a95e93d7 so heavy tree/table junctions stay on the rows of the heavy line. The developer reports JetBrains Mono draws ┣ one row thicker than ━ at 9 pt and 28 pt, then deletes the pair. A step at heavy joins is now the shipped default look, and no test covers ━ ┏ ┗ ┫ ┣ ╋ against ━ any more. Defect class kept alive and silenced.
Fix: keep a heavy-line check with an equivalent oracle (for example, the junction arm ink rows must contain the line's rows and differ by at most 1 row, or compare ┣ with ┃/━ built from the same font), and file the visible 1-row step as a finding for the user's decision. Do not just drop the pair.

[minor] crates/vr-window/src/backend/tests.rs (resize_relays_the_grid_and_scale_grows_the_cells) — tolerance +1 to +2 rows
Scenario: the check says the cell at 2x scale is at least twice the small cell. At +2 the test passes a cell that is 2 rows short, which is still a bounded check (the cell must still scale). The "tallest ink rounds up both sides" reason is plausible; the oracle still catches "scale ignored". Accepted, but the +2 is now a magic number tied to one font.
Fix: optional, scale the tolerance by the font (or compare against the cell's own rounding), not a fixed +2.

[minor] crates/vr-window/src/backend/tests.rs (stacked_vietnamese_marks_differ_from_the_lower_mark_alone, ("a","â","ậ") removed)
Scenario: the test compares only the rows above the body, where ậ equals â (the dot is below), so the pair cannot pass for a correct ậ. The removal is legitimate for this test. Whether the lower dot of ậ is kept inside the cell is covered by every_vietnamese_letter_fits_its_cell_at_every_size_and_line_height (which includes ậ). No loss of coverage.
Fix: none; optional comment on why ậ is not in the list.

[minor] docs/configuration.md:~50 — "A missing font gives a warning and the system font"
Scenario: a configured family that is not installed now falls back to the bundled JetBrains Mono (resolve_family(None) order), not the system font. The doc line is stale. The example block uses `font_family = "JetBrains Mono"` which is now the default, so it shows nothing.
Fix: "A missing font gives a warning and the built-in font"; use another family in the example.

[minor, uncertain] crates/vr-window/src/font.rs:~444 shift_into_cell / fit_height on every alphabetic cluster of the primary family
Scenario: this runs for any configured family, not only JetBrains Mono. shift_into_cell only moves ink no wider than the cell (safe). fit_height squashes any letter whose ink is taller than the cell (it was clipped before), which changes how existing fonts draw tall capitals at line_height 1.0 (squashed instead of clipped). Not a clipping regression (it removes clipping), but a visible change for other fonts that the tests (run only on the default font) do not exercise.
Fix: optional, add one test that runs a non-bundled monospace family if one is installed, or limit fit_height to the overflow it was added for.

## Checked and fine
- Colour test M -> █: the oracle (ink stays inside the cell, colours right) is kept and is stricter for a solid glyph. Pass.
- the_default_family_is_the_fontconfig_monospace_match replaced by the_default_family_is_the_bundled_jetbrains_mono plus a_configured_family_wins_over_the_bundled_one. The old test only ran when DejaVu and the system fontconfig were present, and the system-monospace fallback (generic, candidates) no longer has a test. Acceptable, since bundled is now first; the third tier is unchanged code.
- Fallback order in resolve_family: configured (error if missing) > JetBrains Mono > generic monospace > candidates > any monospace. Correct.
- Fonts: name tables of Regular and Bold read "JetBrains Mono", version 2.304, ttfautohint, copyright "2020 The JetBrains Mono Project Authors", OFL 1.1 text in the name table: the official release files. Sizes 273,900 / 277,828 / 276,840 / 279,832 bytes, about 1.1 MB embedded (to_vec copies into fontdb adds another 1.1 MB in memory; acceptable).
- Licence: OFL text in assets/fonts/JetBrainsMono-LICENSE.txt starts with the copyright line and the OFL 1.1 text; README paragraph and packaging/deb/copyright entry (Files glob, Copyright, License OFL-1.1, Comment) are correct. The deb copyright has no standalone `License: OFL-1.1` text stanza, but it points to the shipped licence file, as the existing icon entry does.
- ANSI palette: values are VS Code Dark+ terminal values, floor 4.5, tests updated and extended; bold_colour tested. Bold hook deferred to TC2 (known gap, not filed).

## Rule check
| Rule | Result | Evidence |
|---|---|---|
| GOLDEN-1 | fail | no snapshot changed, but the ━/┣ oracle was removed with no equivalent (major above) |
| Test-oracle integrity | fail | ━/┣ removed (major); +2 rows and ậ removal accepted (minor) |
| USER-21 | pass | README, docs, comments and tests name only JetBrains Mono / VS Code values |
| USER-25 | pass | README and font_family row are plain and short; no decision IDs (doc line stale, see minor) |
| Licence | pass | OFL file, README, deb copyright present; font headers are official 2.304 |
| Font fallback order and nudge | pass | order correct; nudge bounded to alphabetic primary clusters (minor note on fit_height) |

CHANGES_REQUESTED TC1

## Re-check (fix round 1, 6a7afe7f)
Read the diff 789fe8fd..6a7afe7f only; no tests run (developer reports are in the notes).

- Earlier major (heavy junctions): fixed. `snap_heavy_arms` runs on the clean-glyph path for ┏┓┗┛┣┫┳┻╋, copies ━'s pixels (after `reach_cell_edges`) into every inked column outside ┃'s stem columns, and keeps the stem. All nine heavy pairs are back in `box_junction_arms_line_up_with_the_lines` with the same strict `a != b` oracle at every size and line height, so the check is as strong as the light and double ones. No new finding. Red proof (84 steps) not re-run by me; the pairs are plainly red without the snap since the earlier quirk was the reason for the removal.
- Minor, docs/comments: fixed. configuration.md wording and example (Fira Code), settings.toml and settings.rs comments, and `window.font_missing` in en.toml and vi.toml match the real fallback (bundled font); the two tests that assert the text were updated.
- Minor, non-bundled family: `a_system_family_keeps_vietnamese_letters_inside_the_cell` added; it checks vertical ink at 9/12/20 pt and line heights 1.0/1.2 and skips when only the bundled font exists. Adequate for the `fit_height` concern.
- Minor, resize +2: left as is, accepted (the oracle still fails when scale is ignored). No further action.
- qc F1, `ansi::readable`: correct. HSL lift keeps hue and saturation, a passing colour is returned unchanged (step 0), lift stops at the first step that reaches 4.5:1 and differs from the normal colour, and falls back to white. `from_hsl` handles h = 1.0 (falls to the last arm) and clamps bytes. Colour 0 is set directly to its table value (exempt), the contrast test skips index 0, and the new test checks black stays (0,0,0) and 3:1 from bright black, hue within 0.02 and saturation at least 85 percent for 1..7 and 9..14. Index 7 and 15 (same value) are rightly left out of the saturation check since 15 must differ from 7. The black exemption is only asserted at true colour; at 256 colours `depth.color(0)` is black too, so no gap I can reach.

No blocker or major left.

APPROVED TC1
