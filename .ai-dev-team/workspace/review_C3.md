# Design QA C3 (+ C3b accounts) - mockup options A / B / C

Reviewer: design QA, proxy picker for the user (D88, "Design QA chọn thay tôi"). Tools used: Read, Bash (cat/grep only), Skill.
Judged: mockups/C3/{A,B,C}_{120x36,80x24,L54x12}.txt + .dark/.light.ans (escape codes read for colours), accounts_R58x8_region, 02_ui-spec.md, 04_dev_C3.md, 01_spec.md AC-18.
Not checked: real window renderer (glyph widths), 120x36 free-row count (estimated by the designer from the 120x40 snapshot).

## Scores (1 bad .. 5 good)
| Rule | A bloc | B tháng | C bloc + tháng |
|---|---|---|---|
| REAL (reads as a Vietnamese calendar, not key:value) | 3 - a tear-off page, no month, still `Nên/Kiêng` key lines | 5 - lịch tháng with the lunar day in every cell is the VN wall-calendar convention | 5 - day page + month, both known shapes |
| COMPACT intent (no dead rows, no early wrap) | 5 | 3 - 11 rows used but drops hours, sao, saying | 4 |
| AC-18 content | 5 (120x36 all but xuất hành; 80x24 full) | 2 - no giờ hours, no trực/sao, 80x24 has no lunar month/year and no month/year at all | 3 - 120x36 good; 80x24 no month/year, no trực/sao |
| EASE (today obvious, scan order) | 4 - huge numeral, but other days unreachable | 3 - chip only; 49 cells + 42 dim numbers to scan | 5 - numeral + chip, month at a glance |
| Contrast both themes | 4 - labels in dim (3.95:1 light) | 2 - all lunar digits and the weekday header (data) in dim 3.95:1 light | 4 - labels only |
| Glyph-width risk | 4 - only the accounts `▶ →` | 2 - `●` in the grid rows of every month | 3 - `●`/`○` in two grid rows |
| USER-2 (cat-viewable) | pass | pass | pass |
Pick for the user: **C**. It answers "cuốn lịch đàng hoàng" (month you can scan + today's page), keeps most of AC-18, best EASE. A is the fallback only if the 6-week finding below cannot be solved. B fails contrast and content.

## Findings
| # | Sev | Option | Where (exact cells) | Problem and fix |
|---|---|---|---|---|
| 1 | major | B, C | `{B,C}_80x24.txt` right column rows 16-23 (rule row 16 `LỊCH ───`) | Week strip shows neither month/year nor the solar date; AC-18 needs solar date + weekday. B also shows no lunar month. Fix: rule text `LỊCH · 28/11/2026 ──` (or `Tháng 11/2026`) and keep `Âm lịch 20/10` (C has it; B must add it in place of the unlabelled second numeric row, which reads as a second week). |
| 2 | major | all | only a 5-week month (Nov 2026, Sunday first) is drawn | Worst case not drawn. With Thứ hai first, Nov 2026 itself has 6 week rows (1 / 2-8 / 9-15 / 16-22 / 23-29 / 30); header + 6 + rule = 8 rows, plus tiết, giờ (2), nên, kiêng = 13 > 12 rows at 120x36. Fix: in a 6-week month apply the priority fit: giờ tốt collapses to names-only one row (as in B 120x36 row `Giờ tốt  Tý Sửu Mão Ngọ Thân Dậu`), never clip, never push the grid. The build ships snapshots of a 6-week month at 120x36 and 120x40 and a 4-week month (Feb 2027) so no dead row. |
| 3 | major | B | `B_*.light.ans` lunar digits and header `T2..T7` fg 128,128,128 on white | 3.95:1 on the data itself. Draw lunar digits in `text`, or size them down by position, not colour. B only; reason B is not picked. |
| 4 | minor | A, C (and the welcome today) | light `dim` labels (`Âm lịch`, `Tiết`, `Giờ tốt`, `Nên`, `Kiêng`, weekday headers) | 3.95:1 < 4.5:1. Fix in the welcome `Palette` for light only: dim = #767676 (4.54:1) or darker; do not touch the global token. |
| 5 | major | C, B | `C_120x36.txt` rows 28-32 grid cells `9●`, `23○`; `B` rows 27-30 | `● ○ ▶ →` are East Asian ambiguous width. If the window renderer paints them 2 cells wide, the cell shifts the rest of the row and the C `│` (col 30) jumps. Fix: a build test that every grid row has equal cell width and `│` stays in one column with the real renderer; keep the glyph in a cell that has a spare column (C cells are 4 wide, digits 2: put the marker in the 4th column and leave it blank otherwise); fallback `*` / `o` selectable by one constant. Not colour only: keep glyph + `warn`. |
| 6 | major | all | `*_80x24.txt` row 23 `▶ claude  5h 63% 7d 41% →15:00` | One reset time after two percentages reads as the 7d reset; the clock is the 5h reset. Wrong data in the user's eyes. Fix: `▶ claude  5h 63% →15:00` or `5h 63% · 7d 41%` with no reset. |
| 7 | minor | all | `*_80x24.txt` row 22 `ACCOUNTS ──── 4 · ! 2` | `! 2` is unlabelled. Use `4 · 2 !` with the words in the catalog (`2 limited/login`) when width allows, else keep. |
| 8 | minor | all | 120x36 rows 25-36 of col 58 | The `│` divider stops after the RSS row; accounts and the left calendar touch with a 4-space gap. Continue the `│` through the accounts rows (cell col 58) so the two blocks do not read as one. |
| 9 | minor | C, A | `C_*` page rows `Tháng 11 · 2026` repeated in the rule `LỊCH · Tháng 11/2026`; A rule `Tháng 11 · 2026` and `Tháng 11 năm 2026` on the page | Same text twice. Drop it from the rule (`LỊCH ───── ● mùng 1 ○ rằm`) in C, from the page row in A. |
| 10 | minor | accounts | `accounts_R58x8_region.txt` rows 4-7 | Missing states: no accounts (omit the block), 1 account (one row), more than 7 (`+N more`), codex `signed in` overclaims (it means worked once): label `used · usage not reported` / `đã dùng · không có số liệu`. `login needed` is NEW data: until the tri-state exists the build shows `not used yet` (spec already says it) and never draws `login needed`. All strings via the D55 catalog. |
| 11 | minor | C | `C_120x36.txt` cols 30-54 | Page `Ngày / Tháng / Năm` rows are `key value` pairs again (dim label + value); acceptable (3 short lines) but make the value the stronger colour and keep the labels `Ngày`, `Tháng`, `Năm` out when 120x40 gives the rows back. |

## Leader defaults (D91) judged
- Left-bottom at 120 with narrow right-column fallback for multi-root: accepted. The fallback form must also be drawn in snapshots (not drawn now).
- 80x24 = RECENT 3 + 1 account row: accepted (finding 6/7 fixes apply).
- Week starts Thứ hai: accepted, CN in `crit` at the right end (VN wall and phone calendars; the lịch bloc tradition varies). It makes 6-week months common: finding 2 is mandatory. Mockups were Sunday-first; the build changes one constant and re-checks alignment (today chip column T7 stays).

## Fixes the build must include (pick C)
1. Findings 1, 2, 5, 6 (majors); 3 not applicable to C.
2. Finding 4, 7-10.
3. Hoàng đạo (ok colour) and today chip as in the mockup; chip in the grid AND the page numeral.
4. Snapshots at 40x12 (unchanged), 80x24, 120x36, 120x40, light + dark, plus a 6-week month and the multi-root narrow form.
5. Glyph-width check in the real window, fallback constant.

## Rule check C3
| Rule | Result | Evidence |
|---|---|---|
| REAL | pass (C, B), weak (A) | C: `C_120x36.txt` rows 27-37 grid + page; real data of 2026-11-28 |
| COMPACT (intent) | pass with fix | regions filled 12/12 at 120x36; finding 2 (6-week month) not drawn |
| AC-18 | pass for C at 120x36, fail at 80x24 until finding 1 | `C_80x24.txt` rows 16-23 |
| EASE | pass | main-task table in 02_ui-spec.md; C scan order numeral > month > almanac |
| Contrast dark | pass | `.dark.ans` text 208 / dim 138 on 30 |
| Contrast light | fail for dim labels (#808080 3.95:1) | findings 3, 4; button chip 9.5:1 pass |
| Glyph width | risk, unverified | finding 5 |
| C3b data exists or NEW | pass with fix | spec table; finding 6 wrong reset, finding 10 `login needed` NEW |
| USER-2 | pass | .ans and .txt viewable with cat |
| USER-3 | n-o | the leader asked for options explicitly; user not shown them |

DESIGN_QA_PASS pick=C

## Build review

Reviewer: code + design QA of the C3 build (commit 46f109a in .claude/worktrees/c3). Tools: Read, Bash (git show/grep/cat, one `cargo test -p vr-ide welcome`: 61 passed), Skill.
Judged: snapshots welcome_cal_{nov2026,feb2027,multi_root}_{en,vi} at 80x24/120x36/120x40/40x12, live_80x24.txt / live_120x36.txt, welcome.rs diff, welcome_calendar.rs (left_bottom, moon_glyphs, page_rows_needed), catalog diff, sample of the regenerated snapshots (ai_panel_120x40, slash_list_80x24, welcome_multi_root_80x24).
Not checked: light-theme .ans colours of the new snapshots (text snapshots only); the real window renderer.

### Findings
1. **major** - welcome_calendar.rs:702-719 (`page_rows_needed`, `left_bottom`) + welcome.rs `columns`/`left_column` (live_120x36.txt rows 16-33). The month grid + day page, the thing the user asked for ("cuốn lịch đàng hoàng"), shows only when the left column leaves 11 rows (12 for a 6-week month). On a real launch at 120x36 the left column ends at row 21 after 5 WORKSPACES (and the keyboard-hint banner takes 2 more bottom rows), leaving ~10, so the strip shows: one week row + 6 text lines, no month, no page numeral. A user with ~5 recent workspaces (the usual case) sees the strip nearly always; the full calendar is seen mainly in the empty/clean state. The strip is a decent fallback (week row, lunar date, tiết, giờ) but it is a week, not a calendar: not acceptable as the usual view.
   Smallest fix (left column only, no layout move): `left_column` gets a reserve = `page_rows_needed(today)` and shrinks its own lists before `left_bottom` gives up: WORKSPACES cap 5 -> as low as 2 (and RECENT files cap 5 -> 3) while `rows_left < reserve`, with the lists' existing "+N more"/cap behaviour. At 120x36 with 5 workspaces + banner that frees 3 rows (cap 2) and gives the 11-12 rows; the strip stays only when even the minimum caps do not fit (80x24, multi-root with PROJECT block). Add a snapshot: 120x36, 5 workspaces, 6-week month -> page form; and a test that the page form appears whenever the minimum-cap left column fits. Alternative (bigger): page in the right column under VR-IDE - rejected, the right column is already full at 36 rows.
2. **minor** - welcome_calendar.rs `moon_glyphs` and test: width rule is a copy of vr-window `cell_width` (private), so the test proves the copy, not the renderer; if the window's rule changes the fallback silently stops matching. Fix: make `cell_width` pub(crate)/shared and call it. Note `*`/`o` fallback logic and its two-cell test are otherwise correct.
3. **minor** - strip at 80x24 (nov2026_en_80x24 rows 16-21) drops Nên/Kiêng, Trực/Sao: AC-18 compact content is partial by space, as in C2; accepted, listed for the user's awareness.
4. note - almanac words (Giờ tốt, Nên, Ngày, Thứ Bảy, Âm lịch) stay hard-coded Vietnamese in en as in C2 (D55 gap, acceptable). Catalog: welcome.calendar, cal_weekdays, cal_new, cal_full, cal_month present in en.toml and vi.toml, used via i18n.

### Verified
- REAL-12: Nov 2026 120x36 matches mockup C (rule + legend, grid | page, tiết, giờ, nên, kiêng); differences (Monday first, 6 weeks, 3x3 numeral) are the agreed ones. Feb 2027 shows the hour spans, no dead row (page can chi fills the 6th row). 6-week month: hours collapse to names, nothing clipped, 12/12 rows. Divider `│` continuous; no early wraps at 80x24/120x40/40x12 (40x12 unchanged).
- review_C3 findings 1, 2, 4, 5, 8, 9, 11 handled (rule text carries date, 6-week snapshots, welcome_dim = Indexed(243) = #767676, 4.54:1 on white; marker in 4th column; month only on the page; labels dim / values text). 6, 7, 10 left for A4, region free.
- Sampled regenerated snapshots (ai_panel_120x40, slash_list_80x24, welcome_multi_root_80x24): only the calendar rows behind the screen changed (strip replaces the old block, same row count); nothing else moved. The AI-panel narrow column also gets the strip, fine.
- Code: calendar moved into welcome_calendar.rs, welcome.rs wiring small (`left_column` returns its end row; `strip` flag), no dead code seen, tests assert behaviour, 61 pass.

## Rule check C3 (build)
| Rule | Result | Evidence |
|---|---|---|
| REAL | pass for the page form; fails in the common launch (finding 1) | snapshots vs C_120x36; live_120x36.txt |
| COMPACT | pass | no dead rows (feb2027), no early wrap, 6-week fit |
| AC-18 | pass at 120x36/40; partial at 80x24 (note 3) | snapshots |
| Contrast light dim | pass | #767676 4.54:1 |
| Glyph width | pass with minor 2 | moon_glyphs + test |
| i18n | pass | catalog keys en/vi |
| BASE-16 reuse | pass | Palette, Pen, vr-almanac reused |
| Tests/evidence | pass | 61 welcome tests green |

CHANGES_REQUESTED (finding 1)

## Fix round 1 re-check

Scope: `git diff HEAD` of the c3 worktree (welcome.rs, welcome_calendar.rs, welcome_tests.rs, vr-window backend.rs/lib.rs, 3 changed + 2 new snapshots). Not rerun (developer's guard/test output taken from notes; no test run this round).

Finding 1 (page form in the common launch): resolved. five_workspaces_en_120x36 shows grid + page + tiết/giờ/nên/kiêng, 12 rows, workspaces list kept; live_fix1_120x36.txt matches. Regression: 80x24 and 40x12 unchanged (page_reserve = 0 under 52 columns, so the first candidate is the old caps; compact path untouched); multi-root 120x40 now shows the page (snapshot diff: only RECENT 5 -> 3 and the strip replaced by the page, right column below RSS is blank, same pattern as the 120x36 form). Test weakness (minor): `page_in_left(&rows) || lang == Lang::Vi` skips the CALENDAR check for vi; the `left_has_grid` check covers it, drop the `||`.
Finding 2 (cell_width): resolved. vr-window change is `pub` + re-export only; `render_width` uses it under the `window` feature (default), text width otherwise.

New finding (major) - welcome.rs `left_column`, caps loop `[(cap,cap) ... (2,1)]`. The lists now shrink to as little as 2 recent files and 1 workspace with no indicator: five_workspaces_en_120x36 shows `WORKSPACES` with `1  proj1` and 4 hidden entries, previously visible rows removed, nothing says more exist. A user cannot discover `/ws recent N` or workspace.open_recent from the screen; entries 2-5 silently vanish. (Before the round the cap was 5 with the same silence, but only beyond 5; now 4 of 5 vanish.) Fix, no extra row: put the count in the section rule, e.g. `WORKSPACES · +4` / `RECENT · +3` (catalog key `welcome.more` = "+{n} more"/"còn {n}", only when entries are hidden), and test it in the five_workspaces snapshot. Optional: keep (2,2) as the floor if the 12 rows allow.

Verdict: CHANGES_REQUESTED (hidden-entries indicator; one-line-ish fix). Everything else in the round is approved.

## Fix round 2 re-check

Scope: `git diff HEAD` (rounds 1+2), the two five_workspaces snapshots, the 10 changed older snapshots. No test rerun (notes: vr-ide 1341 green, guard clean).

- Hidden-entries finding: resolved. `section_rule` puts `· +N more` / `· +N mục khác` in the RECENT / WORKSPACES rule with the existing `welcome.more` key (under [welcome] in en and vi), no extra row. five_workspaces en/vi show `RECENT · +3 more`, `WORKSPACES · +4 more` and `GẦN ĐÂY · +3 mục khác`, `KHÔNG GIAN LÀM VIỆC · +4 mục khác`; the vi title + count is 33 cells in a 54-cell rule, the rule line still ends in `─`, no clip or wrap. At the 36-cell 80x24 left column the longest vi form (`... · +12 mục khác`) is 34 cells, still fits. Test for "no count when nothing is hidden" present; the `|| lang == Vi` is gone.
- Older snapshots sampled (palette_vi_80x24, welcome_80x24, nov2026_vi_80x24, cal_multi_root_vi_120x40, welcome_multi_root_120x40): the 80x24 ones change one cell row each (rule now carries `+2`, the true hidden count of 5 recent files with 3 shown); the 120x40 multi-root ones are the round-1 change (RECENT 5 -> 3, page replaces the strip) plus the count. Nothing else moved; 7 other snapshots untouched.

APPROVED
