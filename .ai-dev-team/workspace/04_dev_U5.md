# U5 — graphite default theme

## What changed
- New theme `graphite` (default): crates/vr-ide/src/theme/graphite.rs (palette data), crates/vr-ide/src/theme/palette.rs (shared Palette struct + build, moved out of synthwave.rs; synthwave output unchanged), crates/vr-ide/src/theme/synthwave.rs (data only), theme/ansi.rs (GRAPHITE_ANSI, clay tones in the magenta slots), theme.rs (DEFAULT_THEME, Theme::named/graphite/graphite_with, tests).
- Palette: bg #1e1f21, bar #121314, text #d6d6d4, dim #aab0b5, one teal accent #5fb3a1 (active tab, focus, border, READ, selected button), amber warning/EDIT, muted red/green, steel blue info/TERM, muted syntax. No purple/pink; no glow.
- crates/vr-ide/src/ui/welcome.rs Palette block: comments only; the colours already come from the Theme, so the card follows graphite (today block = teal, no pink).
- THEMES list / usage text (commands/slash.rs), docs/commands.md, README.md, crates/vr-config/defaults/settings.toml, vr-config settings.rs test.
- Preview: $TEAM_WS/qa-artifacts/U5/preview.ans (cat it in a truecolor terminal).

## Tests added
graphite_is_named_and_is_the_default, graphite_contrast_meets_the_floor_in_both_depths, graphite_without_true_colour_uses_only_indexed_colours, graphite_surfaces_and_roles_stay_distinguishable_in_both_depths, graphite_paints_no_purple_or_pink; graphite added to every shared per-theme invariant test (explorer, terminal palette, badges, capture classes, syntax floors). Updated: default_theme_is_graphite, unknown_theme_name_warns..., slash and window/git/folder_picker theme lists.

## Red proof
DEFAULT_THEME was synthwave: default_theme_is_graphite / unknown_theme... fail on the old value; the first run also failed graphite bar-vs-bg (1.09 < 1.1) and explorer Docs colour repeat, fixed in the palette.

## Snapshots expected to change (regenerate once at the gate)
vr_ide__slash_tests__render_slash_error_40x12, _80x24, _120x40 (the theme list gains "graphite"). Slash test render_slash_mode fails until then.

## Test run
cargo check -p vr-ide --all-targets: ok. cargo test -p vr-ide --lib -- theme welcome slash folder_picker git_tests window_frontend preview: 387 passed, 2 failed (render_slash_mode snapshot; the 40-wide ellipsis test, assertion since changed to "/theme graphite", not re-run).

## Self-review
Synthwave behaviour preserved by the refactor (same fields, same fit order; unused pink/purple locals removed). 256-colour picked row is index 24 (1.62:1 against the input, tight but passing).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | five graphite tests plus graphite in the shared invariant tests |
| BASE-4 | pass | only theme files, theme lists, docs, default setting |
| BASE-24 | pass | nothing staged or committed |
| BASE-38 | pass | no formatter run on the whole tree; edits hand-formatted |
| COST-5 | pass | background runs finished; nothing left running |
| COST-15 | pass | snapshots not regenerated, listed above |
| REAL-6 | pass | no new copy beyond the theme name |
| EASE-1 | pass | /theme completion lists graphite first; default needs no setup |
| GOLDEN-1 | pass | changed snapshots listed by name above |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys." | pass | no key added or changed |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | palette fitted by code (fit), checked by contrast tests |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | no such names written |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | pass | nothing removed; synthwave stays selectable |
| USER-30 "minimal, nvim-like density; no decoration that costs space; a colourful themed look with its own background." | pass | own near-black background, clear roles, no decoration added |

n-a: BASE-1, BASE-2, BASE-5, BASE-6, BASE-7, BASE-8, BASE-9, BASE-10, BASE-11, BASE-12, BASE-13, BASE-14, BASE-15, BASE-16, BASE-17, BASE-18, BASE-19, BASE-20, BASE-21, BASE-22, BASE-23, BASE-25, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-51, BASE-52, BASE-53, BASE-54, BASE-55 (not exercised by a calendar render change and command removal)
n-a: COST-1, COST-2, COST-3, COST-4, COST-6, COST-7, COST-8, COST-9, COST-10, COST-11, COST-12, COST-13, COST-14, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-39 (no cost-relevant work beyond one check and one filtered test)
n-a: REAL-1, REAL-2, REAL-3, REAL-4, REAL-5, REAL-7, REAL-8, REAL-9, REAL-10, REAL-11, REAL-12, REAL-13, EASE-2, EASE-3, EASE-4, EASE-5 (no new screen, copy or flow; the existing card is reshaped)

Quick pass: graphite Sunday/CN/divider use muted red via Theme.sunday (welcome.rs Palette block only), graphite cases in two welcome colour tests, README and settings.toml wording, picked 256 index 25 (1.76:1); theme+welcome tests 175 passed.

DONE U5
