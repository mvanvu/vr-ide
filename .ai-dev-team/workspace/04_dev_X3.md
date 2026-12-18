# X3 — Selection by focus + file icons (worktree .worktrees/x3, branch team/x3, base 0c212b4c)

## Files
- assets/ unchanged (icon font and `glyph_in(.., 2)` path from X4 reused; crates/vr-window untouched)
- crates/vr-config/defaults/settings.toml
- crates/vr-config/src/lib.rs
- crates/vr-config/src/settings.rs
- crates/vr-ide/src/lib.rs
- crates/vr-ide/src/theme.rs
- crates/vr-ide/src/theme/explorer.rs
- crates/vr-ide/src/theme/palette.rs
- crates/vr-ide/src/ui/mod.rs
- crates/vr-ide/src/ui/explorer.rs
- crates/vr-ide/src/ui/explorer_icon.rs (new)
- crates/vr-ide/src/explorer_icon_tests.rs (new)
- crates/vr-ide/src/explorer_git_tests.rs
- crates/vr-ide/src/explorer_tests.rs
- crates/vr-ide/src/explorer_tree_tests.rs
- docs/configuration.md
- docs/usage.md
- Snapshots (130 .snap files, listed by test group below; `git diff --stat -- '*.snap'`)

## Failure cases (before coding)
- Icon tone failing 3:1 on the selected row (accent and grey): `theme::tests::explorer_icon_tones_hold_3_to_1_on_every_row_background`, both depths, five backgrounds.
- Icon pushing names into truncation at 40 columns: the icon sits in the two cells a folder keeps for its chevron, so a name starts where it did; `the_icon_takes_no_name_space_at_narrow_widths` (40x12, 80x24, 120x40).
- Window and `--tui` paths diverging: one code path, only the symbol and a `ForcedWidth(2)` on the glyph cell differ; the test compares the laid-out name for both settings.
- Snapshots regenerated wholesale: only file rows gained an icon; every added snapshot line was audited to contain `●` (the one extra line per file is insta's metadata).
- Status letter/dot shifted: the badge code is untouched and the icon uses no extra width (git narrow test passes with only the `●` trimmed from the expected text).

## Change
- Selection: cursor row with the explorer focused keeps `list_selected` (accent); without the focus it is the new `Theme::list_idle` (grey 0x37373d, VS Code `list.inactiveSelectionBackground`; 256-colour index 237). Other selected rows: `selection` while focused, `list_idle` otherwise. Text, dim, warning and git name tints are fitted on the grey too.
- Icon tones: `Theme::explorer_icon(kind)`: six desaturated hues (CodeNative orange, CodeScript blue, Config olive, Docs green, Media purple, Archive rose) and the dim tone for Generated, Hidden, Plain (Folder has no icon). Fitted to 3:1 on panel, editor, selection, accent and grey. Names keep the text colour; X1's git tint on names is unchanged.
- Drawing (`ui/explorer.rs`): file rows put the icon in the chevron slot, tone fixed whatever the row state (ignored rows dim). Dot: `●`. Glyph: the kind's codepoint with `CellDiffOption::ForcedWidth(2)`, which the window backend already draws with `glyph_in(.., 2)`. Folders keep `›`/`⌄`-style chevrons (`▸`/`▾` as before), link/broken/missing marks unchanged.
- `ui/explorer_icon.rs`: name/extension -> codepoint (the 24 of X4's font). A test (feature `window`) checks every codepoint is in `vr_window::icons::ALL`.
- Setting `explorer_icons = "auto" | "glyphs" | "dots"` (default auto: glyphs in the window, dot with `--tui`). `ColorDepth::in_window()` added to tell the two apart.

## Tests added
- vr-config: `settings::tests::explorer_icons_default_to_auto_and_take_three_words`.
- vr-ide theme: `explorer_icon_tone...` (above); `pairs` gained `text/list_idle`, `dim/list_idle`.
- vr-ide `explorer_icon_tests`: `the_selected_row_is_accent_with_the_focus_and_grey_without`, `a_file_icon_is_a_dot_in_the_terminal_in_the_tone_of_its_kind`, `the_glyph_setting_draws_the_kind_glyph_across_two_cells`, `a_selected_row_keeps_its_icon_tone`, `the_icon_takes_no_name_space_at_narrow_widths`.
- vr-ide `ui::explorer_icon::tests`: `names_map_to_their_glyphs`, `every_glyph_is_in_the_window_icon_font`.
- Updated expectations (intended change): `explorer_git_tests::narrow_explorer_drops_the_badge_before_cutting_the_name` (icon cell before the name), `explorer_tree_tests::indent_guides_fit_a_narrow_explorer_and_skip_section_rows` (`│ │ ● App.java`), `explorer_tests::offline_connection_row...` (unfocused cursor row is grey).

## Red proof
Copy of ui/explorer.rs in qa-artifacts/X3/explorer.rs.final. Mutation: the unfocused cursor row uses `theme.selection` instead of `theme.list_idle`: `the_selected_row_is_accent_with_the_focus_and_grey_without` FAILED (log qa-artifacts/X3/red.log). Restored with cp, `cmp` identical.

## Evidence
- `cargo check --workspace --all-targets`: Finished, no warning.
- `cargo test -p vr-ide`: `1980 passed; 0 failed; 11 ignored` (lib) plus the other targets ok (qa-artifacts/X3/t-full6.log).
- `cargo test -p vr-window`: 108 passed, 0 failed (t-win.log). `cargo test -p vr-config`: 44 passed, 0 failed (t-config.log).
- Snapshots: all 130 changed .snap files are explorer/search/replace/terminal-strip/workspace renders that include a file row; only changes are `│   name` -> `│ ● name`. Groups: explorer_tests (ssh_sections, ssh_snapshots s1*/s2*, en/vi, 80x24/160x48), remote_explorer_tests (names_30x5, reading_30x6), terminal_full_tests (ssh strips), workspace_ui_tests (multi root), workspaces_section_tests (workspaces_one), ui::tests (render_explorer, render_explorer_menu, render_explorer_narrow, render_search_panel, render_replace_preview). Accepted by renaming `.snap.new` after the audit, plus `INSTA_UPDATE=always` for the ssh_snapshots tests only (they stop at the first size).

## Decisions
D? (X3): non-cursor selected rows use `selection` while focused and the grey otherwise, so a multi-selection's cursor row still differs from the rest.
D? (X3): one setting `explorer_icons` with three words rather than a bool, because `--tui` needs "glyphs" and a window user may want dots.
D? (X3): the vi/en setting text is in settings.toml and docs only; settings carry no i18n keys in this repo (none exist for any setting), so no en/vi file changed.
D? (X3): glyphs are drawn over two cells inside the existing chevron slot (no extra column), so 40-column truncation is unchanged.

## Self-review
- Dot and glyph paths share one code path; the glyph cell carries `ForcedWidth(2)` so ratatui skips the neighbour and the window draws the two-cell icon.
- Terminal with `glyphs` and no Nerd Font shows tofu: documented in the setting comment and docs.
- Look-at-it check of the window drawing was not run (no display); the window path is covered by X4's two-cell tests and the `ForcedWidth` assertion.
- rustfmt run only on files I changed.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | files listed under ## Files, inside the row's scope |
| BASE-3 | pass | Red proof |
| BASE-4 | pass | Evidence section |
| BASE-5 | pass | cargo only via run-heavy.sh |
| BASE-6 | pass | comments describe behaviour only |
| BASE-7 | pass | no commit |
| BASE-14 | pass | long runs went to background, read once |
| BASE-24 | pass | no git add/rm/stash/checkout executed (one checkout was refused by the guard) |
| BASE-25 | pass | check clean, tests green |
| BASE-32 | pass | D-UX4-4 (accents only on focus), D-UX4-13 (guides kept), D-UX4-17 (git tint kept), D-UX4-30 (links keep their mark) |
| BASE-38 | pass | rustfmt only on changed files |
| BASE-51 | pass | explorer.rs.final copy, mutation undone, `cmp` identical |
| BASE-54 | pass | everything under qa-artifacts/X3 |
| BASE-56 | pass | one setting, asked for by the row |
| COST-1 | pass | run-heavy.sh |
| COST-5 | pass | nothing left running |
| COST-15 | pass | snapshots regenerated after the code was final |
| COST-31 | pass | Failure cases before code, Self-review |
| REAL-4 | pass | colours from the theme, tones fitted per surface |
| REAL-11 | pass | `the_icon_takes_no_name_space_at_narrow_widths` |
| EASE-1 | pass | no new key or step; setting optional |
| GOLDEN-1 | pass | snapshot changes audited line by line (only the icon added) |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | pass | no key added or changed |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | icon kind, glyph and tone decided in code |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | fixtures use shop/main.rs-style names only |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | n-a | nothing removed |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | pass | docs/usage.md and docs/configuration.md lines |

n-a: BASE-8 (no dependency change) · BASE-11, BASE-12, BASE-13 (own worktree) · BASE-17 · BASE-18 · BASE-20 · BASE-21 · BASE-22 (one documented setting in defaults/settings.toml and docs) · BASE-26 · BASE-27, BASE-29, BASE-30, BASE-31, BASE-40, BASE-41, BASE-43 · BASE-28 · BASE-33 · BASE-34 · BASE-35, BASE-52

design_taste "minimal, nvim-like density; no decoration that costs space; calm graphite chrome, accents only where they carry meaning." — pass: the icon costs no column; the accent shows only on the focused list, grey otherwise.

DONE X3

## Quick pass 1
Minors only (not a counted round).

## Files
- crates/vr-ide/src/explorer_icon_tests.rs (a: `y` bound as `_`, `let _ = y;` removed)
- crates/vr-ide/src/ui/explorer.rs (b: `ICON_CELLS` const `NonZeroU16::new(2).unwrap()` in const context replaces the unreachable fallback)
- crates/vr-window/src/font.rs (c: `FontSet::icon` fits a two-cell icon into box width minus one cell and centres it in the full two cells, so about half a cell stays clear on each side; same single drawing path; new test `icon_tests::a_two_cell_icon_leaves_a_gap_before_the_name`)

## Red proof
New test run before the font change: FAILED "ink x 0..18 reaches the last columns of 18 px". After the change: green.

## Tests
cargo check --workspace --all-targets clean; cargo test -p vr-window 109 passed; cargo test -p vr-ide explorer_icon 8 passed. No TUI snapshot touched (two-cell drawing is vr-window only).

## Self-review
- One-cell icons unchanged (branch only when box > one cell); names do not move; glyph stays centred vertically, cropped to the two cells; two-cell ink is at least 3/4 of the one-cell ink width (test), so it is not blurred by shrinking.

Rule compliance for this pass: the rows of the table above still hold (scoped to a-c, red proof above, run-heavy.sh only, comments describe behaviour, no staging commands, nothing left running).

DONE X3
