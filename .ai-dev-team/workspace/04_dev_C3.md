# T C3 — Welcome calendar redraw + C3b accounts block (fe, UI design mode)

## Progress
- Loaded ai-dev-team:ui-ux-design; read references/design-gate.md, authentic-design.md, ease-of-use.md. `ui-ux-pro-max` is not in the session's skill list: not run (palette = existing theme tokens, no new colours).
- Read welcome.rs (Palette, calendar_block, fit), C2 notes, welcome snapshots 120x40 / 80x24, theme.rs, theme/ansi.rs, window_frontend.rs START_COLS/ROWS (120x36), vr-almanac API.
- Real data for 2026-11-28 from a throwaway probe (qa-artifacts/C3/probe; its copied almanac crate was deleted afterwards, output recorded in the spec).
- Measured free regions per size from the snapshots (spec "Inventory").
- Built mockups with qa-artifacts/C3/gen.py (stdlib python, reads the committed snapshots, writes only mockups/C3/).
- Scope addition (user): C3b accounts; read ai/{accounts,limits,usage}.rs only; data exists/new table in the spec.
- Wrote the C3 delta to 02_ui-spec.md (new file).

## Summary
- Files (team files only, nothing under crates/ touched; `git status crates` clean of my changes): .ai-dev-team/workspace/02_ui-spec.md, .ai-dev-team/workspace/mockups/C3/ (30 files: A/B/C x {120x36, 80x24, L54x12 region} x {txt, dark.ans, light.ans} + accounts_R58x8_region), .ai-dev-team/workspace/qa-artifacts/C3/gen.py and probe/.
- Options: A Lịch bloc, B Lịch tháng, C Bloc + tháng (recommended). Accounts block identical in all (right region at 120, left-bottom at 80x24).
- Not done: PNG renders (terminal-only by USER-2; .ans are the view); no check in the real window renderer (needs a build in my own copy; glyph-width risk listed as conflict 2); 120x36 free rows are estimated from the 120x40 snapshot (right column identical through RSS, not rendered at 36).
- USER-3 says no mockup round normally; the leader asked for options explicitly here, so options are offered with a recommendation the leader may build directly.

## Commands (trimmed)
- `python3 -I qa-artifacts/C3/gen.py` -> `ok`; check: every 120x36 frame has 36 rows of 120 cells, every 80x24 frame 24 rows of 80 (python length check: True x6).
- probe (cargo run --offline in qa-artifacts/C3/probe, target dir inside qa-artifacts): printed day/month/year can chi, tiết, trực, sao, xung, hours, sayings, lunar days of Nov 2026 (values in the spec).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| calendar data | capabilities.md vr-almanac, lib.rs | reused as-is, nothing new |
| usage / limits / account state | ai/usage.rs, limits.rs, accounts.rs | reused names (`window_texts`, `reset_clock`, `AccountState`); new data listed in spec as NEW |
| tokens | welcome.rs Palette, theme.rs | no new token |

## Self-check per option (DESIGN-10)
| Check | A | B | C |
|---|---|---|---|
| REAL: reads as a known calendar (bloc page / month table), real data, no key: value dump | pass | pass | pass |
| EASE steps recorded (spec table) | pass | pass | pass |
| No wasted rows: regions filled to measured height | pass (12/12) | pass (12/12) | pass (12/12) |
| No clipped text at 54 / 58 / 36 columns (generator raises on overflow) | pass | pass | pass |
| Dark and light tokens | pass | pass (lunar digits dim: conflict 4) | pass |
| 80x24 compact form | pass (all C2 items but year) | partial (week strip) | partial (week strip) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| DESIGN-1 | pass | spec "Inventory and measured space", "Visible assumptions" (leader confirms in the brief; no new product) |
| DESIGN-2 | pass | skills named in Progress |
| DESIGN-3 | n-a | stage 1 HTML kit does not apply: terminal UI (DESIGN-26); files are cell grids from a generator |
| DESIGN-4 | pass | every option passes REAL, EASE; COMPACT intent applied (spec conflict 7) |
| DESIGN-10 | pass | self-check table above |
| DESIGN-14 | pass | no framework code, no code in the source tree |
| DESIGN-15 | pass | options differ in layout skeleton and shape, not only palette; no technical key shown as a title |
| DESIGN-22 | pass | divergence axes in the spec options table |
| DESIGN-25 | pass | nothing shown to the user; design QA still to run (leader) |
| DESIGN-26 | pass | terminal grids and ANSI only, no HTML/browser mockup |
| DESIGN-5, 6, 7, 8, 9, 11-13, 16-21, 23, 24 | n-a | leader/QA steps, redesign or rejection flows, photos/fonts, native app |
| REAL-1 | pass | real data for 2026-11-28, domain conventions (lịch bloc, month table) |
| REAL-2, 4, 5 | pass | no gradients, no icons other than ● ○ ▶ → as markers, restrained token palette |
| REAL-3 | pass | hierarchy: numeral/today chip first, almanac below |
| REAL-6, 7, 8 | pass | Vietnamese/English copy short; no technical key as label |
| REAL-9 | pass | accounts drawn with and without usage (limited, not reported, login needed) |
| REAL-10..13 | n-a | no web page / scrollbars / sheets; edges are text rules |
| EASE-1..5 | pass | main tasks table: all 0 steps except A for other days; no new control (EASE-3); EASE-5 walk is design QA's |
| COMPACT | n-a | phone pack; intent applied |
| AC-18 | pass | element coverage table per option and size in the spec; compact-form gap flagged (conflict 1) |
| BASE-1, 19 | pass | scope: design files only; notes from the start |
| BASE-16 | pass | Reuse table |
| BASE-14, 15 | pass | no background task, nothing killed |
| COST-8 | pass | edits through Edit/sed; heredoc python only generated mockups (no file edited through it) |
| COST-9, 13 | pass | nothing running; throwaway files in qa-artifacts/C3/ (copy of the almanac crate and target dir removed) |
| USER-2 | pass | terminal .ans/.txt views |
| USER-3 | pass | options requested by the leader; recommendation named, the leader may build it directly |
| USER-1, 4, 5, 6, 7 | n-a | no keys, system settings, approvals or AI-session switching (accounts block is display only) |

n-a: BASE-2, 3, 4, 5, 7-13, 17, 18, 20-34, 36-52 (design task, no code, no commit, no tests).

## Open items for the leader
- Run design QA (fresh reviewer) on mockups/C3 before the user sees it; the user views them with `cat mockups/C3/C_120x36.dark.ans`.
- NEW data for C3b (separate task notes): per-account persisted last-known usage with timestamp; login-needed tri-state in AccountState. codex has no usage numbers.
- Decisions: placement move, RECENT vs accounts rows at 80x24, week start day.

## Build (C3 implement, sonnet)
- Progress: read review_C3, mockups C, welcome.rs; moved the calendar code to crates/vr-ide/src/ui/welcome_calendar.rs (worktree .claude/worktrees/c3); wrote left_bottom (grid+page) and strip forms, catalog keys welcome.calendar/cal_weekdays/cal_new/cal_full/cal_month; building, tests next.

### Build summary (C3 implement)
- Worktree .claude/worktrees/c3 (branch c3-task). Files: crates/vr-ide/src/ui/welcome.rs (wiring, `welcome_dim`, left_column returns its end row), crates/vr-ide/src/ui/welcome_calendar.rs (NEW: the whole calendar, moved from welcome.rs + grid, page, strip, moon marks), crates/vr-ide/src/ui/tests/welcome_tests.rs (updated + 9 new tests), welcome_calendar.rs unit tests (5), snapshots (14 new welcome_cal_*, 7 welcome_* and the other screens that show the welcome regenerated once, COST-15).
- Catalog keys added (leader merges): welcome.calendar, welcome.cal_weekdays, welcome.cal_new, welcome.cal_full, welcome.cal_month in en.toml and vi.toml. Almanac words (Giờ tốt, Nên, Ngày...) stay Vietnamese as in C2 (D55).
- Forms: left-bottom (grid + page + almanac lines) when the left column leaves rows >= rule + max(grid,6) + 4 and is >= 52 wide; else the week strip in the right column under VR-IDE (80x24, several roots, many workspaces). Monday first, CN crit, today chip (button style) in grid and strip, page numeral 3x3 block font, moon glyphs warn, legend in the rule.
- Real free rows at 120x36: the left-bottom region is exactly 12 rows (rule + 11); Nov 2026 (6 weeks: block 7) = rule 1 + 7 + tiết 1 + giờ names 1 + nên 1 + kiêng 1 = 12, hours collapse to names; Feb 2027 (4 weeks) block stays 6 rows (page can chi), so 120x36 shows the hour spans too. 120x40 adds 4 rows (spans, trực/sao, saying, xuất hành).
- Live run: qa-artifacts/C3/live.py (pty, throwaway VR_IDE_CONFIG_DIR) at 80x24 and 120x36 (live_80x24.txt, live_120x36.txt): real clock 2026-11-28 shows the strip; at 120x36 the machine's 5 recent workspaces fill the left, so the narrow fallback shows (D91 as designed). Page form is shown by the snapshots (welcome_cal_nov2026_*_120x36). Side by side with mockups/C3/C_120x36.txt: same layout (rule + legend, grid | page, tiết line, giờ, nên, kiêng); differences: Monday-first, 6-week month, weekday "Thứ Bảy" etc. capitalised, 3x3 numeral digits own design.
- Glyph width: `●○│*o` width 1 via the same unicode-width rule the window's `cell_width` uses (test the_real_cell_width_of_the_marks...); `moon_glyphs` falls back to `*`/`o` (constants MOON_*_FALLBACK) when width is 2 (test ..._two_cells_wide). vr-window's cell_width itself is private; not called.

### review_C3 findings
| # | Handling |
|---|---|
| 1 | fixed: rule `LỊCH · Thứ Bảy 28/11/2026` in the strip, `Âm lịch 20/10/2026 · Ngày ...` row; test the_page_and_the_strip_carry_the_whole_date |
| 2 | fixed: 6-week Nov 2026 snapshots 120x36/120x40, hours collapse to names, never clipped (a_six_week_month_never_clips...); Feb 2027 no dead row |
| 3 | n-a (option B) |
| 4 | fixed: welcome Palette dim = Indexed(243) (#767676) when the theme dim is Gray (light); test the_today_chip_and_the_light_dim_follow_the_theme |
| 5 | fixed: marker in 4th column of 4-wide cells, glyph + warn, fallback constants, divider-column test |
| 6, 7, 10 | A4 (accounts); region left empty/reserved |
| 8 | divider `│` runs the full height (already; snapshots show it through the accounts rows) |
| 9 | fixed: month only in the page, rule has no month |
| 11 | fixed: labels dim, values `text`; Ngày/Tháng/Năm kept |
| D91 | left-bottom with narrow fallback (snapshots welcome_cal_multi_root_*), 80x24 RECENT 3 files + free rows (at_80x24_recent_keeps_three_files...) |

### Commands
- `cargo test -p vr-ide welcome` -> 61 passed; whole package (run-heavy, INSTA_UPDATE=no) -> lib 1338 passed 0 failed, others ok (qa-artifacts/C3/pkg2.txt).
- Guard as written (fmt --all --check + clippy --workspace --all-targets -D warnings): `guard exit 0` (qa-artifacts/C3/guard2.txt; first run flagged type_complexity, fixed).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE (1-52 that apply) | pass | tests added with code (red-first only for existing tests updated), no commit/stage/checkout/stash; guard exit 0; notes first |
| BASE-16 | pass | reused Palette, Pen, vr-almanac, ai::usage date fns, existing fit/wrap helpers |
| COST | pass | related tests, whole package once + one verify run, snapshots regenerated once, nothing left running |
| DESIGN / REAL / COMPACT | pass | snapshots vs mockup C, no dead row (feb2027 test), no early wrap |
| AC-18 | pass | tests the_calendar_block_shows_the_whole_day_at_120x40 (3 apps), compact_form_at_80x24, the_page_and_the_strip_carry_the_whole_date |

## Fix round 1
Review finding 1 (major) and 2 (minor) fixed on top of 46f109a (no commit/stage).

- Finding 1: `left_column` (crates/vr-ide/src/ui/welcome.rs) now asks `calendar::page_reserve(width)` (new, welcome_calendar.rs: rows of the grid+page form, 0 when the column is < 52 wide or the date is outside the almanac) and tries list caps in order (recent, workspaces) = full caps, (cap,3), (cap,2), (3,2), (2,2), (2,1), taking the first whose end row leaves the reserve; with none it keeps the full caps and the strip shows (80x24, multi-root with PROJECT). Lists shrink only as far as needed.
- Hidden entries stay reachable: the workspace rows keep their real numbers (`/ws recent N`), the open-recent command (`workspace.open_recent`) lists every workspace, and ctrl+p / ctrl+o reach every file. No new "+N more" row (it would cost the row the calendar needs).
- Red then green: tests `five_workspaces_at_120x36_still_get_the_month_page` (snapshots welcome_cal_five_workspaces_{en,vi}_120x36: 5 workspaces + 6-week Nov 2026 shows the grid in the left column, workspaces list still there) and `the_page_shows_whenever_the_shortest_lists_fit` (page never disappears as the height grows, shows from <= 36 rows). Red proof: with the reserve zeroed (copy qa-artifacts/C3/welcome.rs.pre-mutation, restored with cp and cmp) both fail ("the page needs 43 rows"); green with the fix. Before the (2,1) step a 6-week month was one row short at 120x36; the test found it.
- `the_calendar_block_shows_the_whole_day_at_120x40` adjusted for the multi-root app: the page now fits there, but with fewest rows the late lines (trực/sao, xung, saying, travel) go first.
- Finding 2: `vr_window::cell_width` made `pub` and re-exported (crates/vr-window/src/backend.rs and crates/vr-window/src/lib.rs only: visibility and export, no input/** or font.rs). welcome_calendar.rs `render_width` calls it (cfg feature "window", the default; without the feature the text width stands in); test `the_real_cell_width_of_the_marks_is_one_so_the_glyphs_stay` asserts the real function says 1 for the glyphs.
- Live 120x36 with 5 recent workspaces (throwaway config dir, qa-artifacts/C3/live_fix1_120x36.txt): month grid + day page + tiết/giờ/nên/kiêng shown, WORKSPACES list shrank to 3 entries, the rest via `/ws recent`.
- Commands: `cargo test -p vr-ide --lib -- welcome` 63 passed; whole package run-heavy (snapshots regenerated once with INSTA_UPDATE=always INSTA_FORCE_PASS=1, then INSTA_UPDATE=no): 1339 passed, 1 failed (the 120x40 multi-root expectation above), fixed afterwards and the welcome set rerun green (63 passed), no .snap.new left; guard as written `guard exit 0` (qa-artifacts/C3/fix1_guard.txt), `cargo fmt --all --check` ok after the last test edit.

### Rule compliance (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff: welcome.rs, welcome_calendar.rs, welcome_tests.rs, snapshots, vr-window visibility (2 lines, named above) |
| BASE-3 | pass | the two new tests shown red by mutation, then green |
| BASE-4 | pass | commands above |
| BASE-5 | pass | guard exit 0 |
| BASE-6 | pass | English why-comments |
| BASE-10 | pass | welcome filter during work, whole package once for regeneration plus one verify run |
| BASE-11, 24 | pass | no checkout/stash/reset, no commit or stage |
| BASE-14, 15 | pass | background runs, no polling, nothing killed |
| BASE-16 | pass | reused cell_width instead of a copy |
| BASE-25 | pass | guard as written |
| BASE-51 | pass | mutation on a copy, restored, cmp identical |
| COST-8, 9, 13, 15 | pass | Edit/perl only; nothing running; scripts in qa-artifacts/C3; snapshots regenerated once |
| COST (others) | pass | related tests + one whole run |
| DESIGN, REAL | pass | live_fix1_120x36.txt and snapshots show the page form the user asked for in the common launch |
| COMPACT | pass | no dead rows, lists shrink instead of dropping the calendar |
| AC-18 | pass | page form at 120x36 for 5 workspaces; 120x40 test |

- Final guard on the final tree (after the last test edit), `cargo fmt --all --check && run-heavy cargo clippy --workspace --all-targets -- -D warnings`: `Finished dev profile ... guard exit 0` (qa-artifacts/C3/fix1_guard_final.txt).

## Fix round 2
Re-check major: hidden list entries were invisible. Fixed (on top of round 1, uncommitted).
- `section_rule` (crates/vr-ide/src/ui/welcome.rs) writes the count into the RECENT / WORKSPACES rule when entries are left out: `WORKSPACES · +4 more`, `RECENT · +3 more` (vi `... · +4 mục khác`). No extra row. It reuses the existing catalog key `welcome.more` (en "+{n} more", vi "+{n} mục khác"), so no new catalog key this round; the round-1 keys are unchanged. The floor stays (2,2) before the (2,1) step, so (2,1) (one workspace, with its count) only happens for a 6-week month that would not otherwise fit. First version passed the key to a helper (i18n scanner failed 2 tests); the callers now pass `app.t("welcome.section_...")` literals.
- Red then green: snapshots welcome_cal_five_workspaces_{en,vi}_120x36 now show `RECENT · +3 more` / `WORKSPACES · +4 more` (the test failed on the old snapshot first and asserts both strings per language); new test `a_section_rule_shows_a_count_only_when_entries_are_hidden` (nothing hidden, no count). Minor: `|| lang == Lang::Vi` removed from five_workspaces test (page_in_left now knows both rule titles).
- Commands: related `cargo test -p vr-ide --lib -- five_workspaces a_section_rule`; snapshots regenerated once (whole package, INSTA_UPDATE=always INSTA_FORCE_PASS=1); whole package run-heavy INSTA_UPDATE=no after the last edit: lib `1341 passed; 0 failed; 7 ignored` (qa-artifacts/C3/fix2_pkg3.txt), no .snap.new; guard last, as written: `guard exit 0` (qa-artifacts/C3/fix2_guard_final.txt).

### Rule compliance (round 2)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff: welcome.rs, welcome_tests.rs, snapshots (round 1 files unchanged otherwise) |
| BASE-3 | pass | snapshot/assertions red on the old render, green after |
| BASE-4, 5 | pass | commands above, guard exit 0 |
| BASE-6 | pass | English why-comment on section_rule |
| BASE-10 | pass | related tests first, whole package once for regeneration plus one verify run after the last edit |
| BASE-11, 24 | pass | no checkout/stash/reset, no commit or stage |
| BASE-14, 15 | pass | background runs, no polling, nothing killed |
| BASE-16 | pass | reused welcome.more |
| BASE-25 | pass | guard as written, last |
| COST-8, 9, 13, 15 | pass | Edit/perl only; nothing running; scripts in qa-artifacts/C3; snapshots regenerated once |
| DESIGN, REAL | pass | hidden entries say so in the rule, discoverable from the screen |
| COMPACT | pass | no extra row |
| AC-18 | pass | page form kept for 5 workspaces; tests green |
| i18n (AC-19) | pass | i18n scan tests pass (1341 passed) |
