# T6 notes: terminal + AI panel follow the IDE theme (AC-10)

Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-aae4d71753e63df38, branch worktree-agent-aae4d71753e63df38. Nothing staged or committed.
(This file replaces an older, untracked `04_dev_T6.md` of an earlier run's docs task that sat in the worktree copy; it is saved as `qa-artifacts/T6/old_04_dev_T6.md`.)

## Before
- Both panels draw through `ui/terminal_view.rs::render_cells`, using `Theme.terminal_fg/bg/selection` from `theme/ansi.rs::panel_colors`: pure black bg, Homebrew green text (#28fe14), dark green selection, the same in every theme (FR-32). ANSI tables were tuned for black.
- Result: terminal and AI looked alike (black/green) and unlike the editor. The AI panel differed only by ordinary tab colours.

## After
- synthwave / dracula: `terminal_bg/fg/selection` = the theme's `text.bg`, `text.fg`, `selection.bg`.
- dark / light: the editor sits on `Color::Reset` (host terminal in a TUI; the window palette in the native window). The panels use exactly what the native window paints for Reset (`window_frontend::palette_for`, which is vr-window's default palette for dark): dark bg #1e1e1e / text #e5e5e5, light bg #ffffff / text #1f2328, selection = the editor's own (239 / 153). So **in the native window the panels equal the editor surface in dark and light too** (test `the_palette_follows_the_theme` checks `palette_for(name)` against `terminal_bg/fg`). **In `--tui`** the editor shows the host terminal's background, which is unknown, so the panels are the same fixed surface and may differ from the user's terminal background; that is the only place they can differ from the editor.
- ANSI 16: `ansi::palette` moves each colour toward the panel text colour until >= 3:1 on the bg at the active depth (`readable`); new `LIGHT_ANSI` table.
- AI panel: same surface; `Theme::ai_accent()` (= `mode_ai.bg`) on the active tab text, the `+` button and the left border while unfocused (focused keeps `theme.focus`).
- Programs' own truecolour / 256 colours pass through unchanged (`style_with` untouched). Theme switch repaints at once (colours are read from the theme each frame; tests switch `settings.theme` between draws).
- Cursor: TUI = hardware cursor; window = cell's default text colour, now the theme text. No token added. User theme files: none exist, n-a.

## Tokens and contrast (WCAG)
| theme | bg | text | text/bg | selection | text/sel | AI accent |
|---|---|---|---|---|---|---|
| synthwave | #1a1028 | #f6eefc | 16.15 | #43296a | 10.52 | purple (mode_ai) |
| dracula | #282a36 | #f8f8f2 | 13.36 | #44475a | 8.59 | cyan |
| dark | #1e1e1e | #e5e5e5 | about 13 | idx 239 | about 7 | idx 141 |
| light | #ffffff | #1f2328 | about 15 | idx 153 | about 11 | idx 91 |
Test floors (both depths): text 4.5, text on selection 3.0, all 16 ANSI 3.0, accent 3.0 on tab bar and panel, accent differs from the terminal's active tab colour. (dark/light rows computed by hand from the hex values, the test enforces the floors.)

## Red proof (BASE-3, BASE-51), log `qa-artifacts/T6/redproof.log`, script `redproof.sh`
Each mutation was made on a project file with a saved copy in `qa-artifacts/T6/final/`, undone with `cp` and `cmp` (every run ended `restored ... (cmp ok)`).
| mutation | red test and output |
|---|---|
| M1 synthwave and dracula panel back to black/green | `theme::tests::terminal_and_ai_panels_follow_the_theme` FAILED (left Rgb(0,0,0) right Rgb(40,42,54)); `terminal_tests::panel_default_background_is_the_terminal_token_in_every_theme` FAILED (synthwave, Rgb(0,0,0) vs Rgb(26,16,40)). The AI view test passed under M1 at that time; I then added the "same surface as the editor" assertion to it, so it now also fails there (not re-run under the mutation). |
| M2 AI panel stops using the accent | `ai_panel_follows_the_theme_and_wears_the_accent` FAILED ("synthwave: border", Rgb(45,226,230) vs Rgb(199,125,255)) |
| M3 ANSI not fitted (floor 0) | theme test FAILED ("ANSI 0 Indexed(240) on Indexed(234)") |
| M4 accent = terminal active tab colour | theme test FAILED ("AI accent vs terminal tab", White == White) |

## Colour evidence for design QA
`qa-artifacts/T6/ans/{synthwave,dracula,dark,light}-120x40.ans`: truecolor ANSI dumps of the TestBackend buffer (editor left, AI panel right with 2 sessions, terminal panel bottom-left with the 16 ANSI colours as sample lines); view with `cat`. Made by a throwaway test (removed again, file restored and cmp-checked). In dark/light the editor's Reset colours are shown as the default terminal colours (no host terminal in the dump), the panels as their fixed surfaces.
Window screenshot: not possible. `import -display :0 -window root` fails ("Resource temporarily unavailable") and no wayland capture tool is installed; the native window was not built or launched. Window colours are evidenced by the `palette_for` test above instead.

## Files
Code: crates/vr-ide/src/theme.rs, crates/vr-ide/src/theme/ansi.rs, crates/vr-ide/src/theme/synthwave.rs, crates/vr-ide/src/ui/ai_view.rs (colours only). Tests: crates/vr-ide/src/theme.rs (`terminal_and_ai_panels_follow_the_theme` replaces the black/green test), crates/vr-ide/src/terminal_tests.rs, crates/vr-ide/src/ui/tests/ai_view_tests.rs (`ai_panel_follows_the_theme_and_wears_the_accent`), crates/vr-ide/src/window_frontend_tests.rs (dark/light palette equals the panels).

## Commands (final code; `qa-artifacts/T6/final.log`, `final2.log`)
- `theme::` 29 passed; `ai_view_tests::` 16 passed; `terminal_tests::` 57 passed; `window_frontend_tests::` 16 passed; full `cargo test -p vr-ide --lib` 1165 passed, 0 failed, 7 ignored (before the last one-line format fix of a test file; `ai_view_tests::` re-run after: 16 passed).
- Guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`: `FMT-OK`, clippy `Finished dev profile` with no warnings; `cargo clippy -p vr-ide --no-default-features`: `Finished`.
- vr-term untouched, not run.

## Doc lines for T4
- "The terminal and AI panels use the active theme's background, text, selection and 16 ANSI colours; the AI panel is told apart by its accent on the tab bar and left border."
- "In dark and light the panels use the native window's own surface colours, so they match the editor there; with --tui they are a fixed surface because the editor uses your terminal's background."

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-10 | pass | `theme::tests::terminal_and_ai_panels_follow_the_theme`, `ai_view_tests::ai_panel_follows_the_theme_and_wears_the_accent`, `terminal_tests::panel_default_background_is_the_terminal_token_in_every_theme`, `window_frontend_tests::the_palette_follows_the_theme`; .ans dumps in qa-artifacts/T6/ans |
| BASE-1 | pass | diff only in theme/*, ai_view.rs colours, their tests |
| BASE-3 | pass | red proof table above |
| BASE-4 | pass | Commands section, final.log / final2.log |
| BASE-5 | pass | guard and tests ran through run-heavy.sh; nothing left running |
| BASE-6 | pass | English code, comments and notes |
| BASE-10 | pass | related modules plus one lib run for the shared theme; no all-guards run |
| BASE-11 | pass | no stash/checkout/restore/reset used |
| BASE-14 | pass | long commands as background tasks, no wait loops |
| BASE-15 | pass | no kill by name; nothing started that needed stopping |
| BASE-16 | pass | reused `Theme::mode_ai`, `selection`, `window_frontend::palette_for`; `ai_accent` is a derived getter, no new field |
| BASE-18 | pass | no sub-agents started |
| BASE-19 | pass | this file, written at the end after earlier progress in the report |
| BASE-24 | pass | no git add/commit/stash |
| BASE-25 | pass | guard output above |
| BASE-32 | pass | D7/D21 kept: AI differs only by accent, panels follow the theme |
| BASE-38 | pass | rustfmt run only on files I changed |
| BASE-51 | pass | `cp` + `cmp` after every mutation (redproof.log) |
| COST-1 | pass | heavy commands via run-heavy.sh |
| COST-5 | pass | no browser/server started |
| COST-8 | pass | Edit tool and `perl -pi` only |
| COST-9 | pass | nothing left running |
| COST-13 | pass | scripts in qa-artifacts/T6 and the scratchpad; `$TEAM_TOOLS` untouched |
| COST-15 | pass | the only snapshot files are unchanged; the .ans dumps were generated once after the final colour code |
| COST-16 | pass | logs in qa-artifacts/T6 read by summary/tail |
n-a: BASE-2 (no contracts), BASE-7 (no commit), BASE-8 (no dependency), BASE-9 (no input boundary), BASE-12, BASE-13 (nothing written outside the repo; no untracked file deleted, the old untracked notes file was copied first), BASE-17 (no toolchain change; nothing in $TEAM_TOOLS), BASE-20 (nothing removed except the old black/green constants and test, searched: `panel_colors` and `PANEL_*` had no other readers), BASE-21 (no secrets), BASE-22 (no new names of that kind), BASE-23 (single entry path), BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-33, BASE-34, BASE-35 (no USER-n line applies to colours here beyond design_taste), BASE-36, BASE-37 (not a runtime-defect fix), BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45 (AC-10 is in the spec), BASE-46 (no qc walk), BASE-47, BASE-48, BASE-49, BASE-50 (developer, not verifier) · COST-2, COST-3 (no polling), COST-4 (no suite per fix round beyond one lib run), COST-6, COST-7, COST-10, COST-11, COST-12 (leader), COST-14, COST-17, COST-18, COST-19, COST-20, COST-21 (qc only).
Counts: pass 25, n-a lines above for the rest.

Nothing left running.

## Round 1 (supersedes the dark/light description above)
1. dark / light panels now use `Color::Reset` for background and default text, like the editor (`terminal_bg == terminal_fg == Reset`, selection = the editor's own). In `--tui` and in the native window the panels equal the editor; the window draws Reset through `window_frontend::palette_for`, which is now the single source (the fixed RGB pair and the duplicated light hex values are gone from `theme.rs`). Contrast checks for dark/light run against that palette in `window_frontend_tests::the_palette_follows_the_theme` (assumption stated in the test comment: Reset is drawn as `palette_for(name)`): text 4.5, text on selection 3.0, all 16 ANSI 3.0. On a host terminal whose theme differs from the window's palette the ANSI table is only guaranteed for that palette (leader decision D45 b).
2. Brights: `LIGHT_ANSI` redone (dark to light greys 0/8/7/15 = #3a3a3a #6c6c6c #808080 #949494; green #005f00 / #008700, yellow #875f00 / #af8700, blue #0000d7 / #005fff, cyan #005f87 / #0087af, red #af0000 / #d70000, magenta #870087 / #d700d7), all >= 3:1 on white after 256-colour snapping (checked by the window test). `NEUTRAL_ANSI` black raised to #767676 so it reads on the window's dark background. `ansi::palette` now also keeps a bright colour off its normal one when 256-colour snapping would merge them (dracula / synthwave). Test: `terminal_and_ai_panels_follow_the_theme` asserts normal != bright for ANSI 0..7 in every theme and both depths.
3. Typo in the `terminal_tests.rs` comment fixed.

Red proof (`qa-artifacts/T6/redproof2.log`, `redproof2.sh`; copies in `qa-artifacts/T6/final/`, each run ended `restored ... (cmp ok)`):
| mutation | red |
|---|---|
| M5 light green back to #007a00 | theme test: "ANSI 2 and its bright one", Indexed(28) == Indexed(28) |
| M6 bright may snap onto normal | theme test: "ANSI 1 and its bright one", Indexed(203) == Indexed(203) |
| M7 dark panel back to fixed RGB | theme test and `window_frontend_tests::the_palette_follows_the_theme`: (Rgb(30,30,30), Rgb(229,229,229)) != (Reset, Reset) |
The Reset tests were also red before the code change (same output as M7).

Dumps regenerated after the final code (throwaway test, removed, file restored and cmp-checked): `qa-artifacts/T6/ans/*-120x40.ans`. In dark and light the panels now show the terminal default colours exactly like the editor.

Commands (`qa-artifacts/T6/round1.log`): `FMT-OK`; `cargo clippy --workspace --all-targets -- -D warnings` Finished, no warnings; `cargo clippy -p vr-ide --no-default-features` Finished; `theme::` 29 passed, `terminal_tests::` 57 passed, `ai_view_tests::` 16 passed, `window_frontend_tests::` 16 passed.

Rule compliance for this round: AC-10 pass (tests above), BASE-3 pass (red proof), BASE-51 pass (cp + cmp), BASE-25 pass (guard above), BASE-38 pass (rustfmt on changed files only), all other rows of the table above unchanged. Nothing left running.
