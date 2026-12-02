# UI Spec: vr-ide welcome

(File created by C3; earlier welcome decisions live in 01_spec.md AC-18 and 04_dev_C2.md.)

## C3 delta: welcome calendar block and C3b accounts block

Status: options for design QA. The user sees nothing before design QA PASS (DESIGN-25). Terminal-only (USER-2): every
mockup is a cell grid `.txt` plus truecolor `.dark.ans` / `.light.ans` to `cat` in a terminal.

### Complaint
User 18:35: "Lịch welcome nhìn phát gớm mà cũng coi được, vẽ thành cuốn lịch đàng hoàng". The C2 block is
`key: value` lines (Ngày / Tiết / Giờ tốt / Trực / Nên / Kiêng) under the system meters: usable, but it reads as a data
dump, not as a calendar (REAL-1, REAL-3). Scope addition (user, batched): "đưa thông tin các account hiện có (thông tin sử dụng,
trạng thái kết nối) ra ngoài welcome luôn" = block **C3b accounts**, drawn in every option.

### Main tasks (EASE-2)
| Task | Start | Steps now | Steps in every option |
|---|---|---|---|
| Know today: weekday, lunar date, hoàng/hắc đạo | welcome | 0 | 0 |
| See giờ hoàng đạo and nên/kiêng of today | welcome | 0 | 0 |
| Find another day of this month and its lunar date | welcome | impossible | A: not possible (day page only), B/C: 0 (month grid) |
| See which AI account has room / is limited / needs login | welcome | 3+ (open AI view, `/ai usage` per account) | 0 |

### Inventory and measured space (real, from the C2 snapshots)
Product: terminal IDE welcome screen (desktop window and `--tui`). Sizes the welcome gets: 40x12 (compact, one column),
80x24 (`--tui` typical), 120x36 (desktop window start size: `window_frontend.rs` START_COLS/START_ROWS), 120x40 (snapshot).
Two columns at 80 and 120: left content width 36 / 54, right content width 36 / 58 (measured from the snapshots).
- 80x24: right column has rule + 6 rows under RSS (C2 shows 6 detail rows); left column has rule + 1 row free under RECENT
  (RECENT keeps its 3 files).
- 120x36: right column has rule + 7 rows under RSS (RSS is row 25, calendar rule row 27); left column has a blank row, then
  rule + 11 rows (RECENT ends row 21, rows 23..34 free; 12 rows including the rule). The right column through RSS is identical to the 120x40
  snapshot (assumption: the meters do not shrink with height, to be re-measured by the build).
- 120x40: 4 more rows of both free regions (left 16, right 11) — every option adds the dropped rows back there.
- 40x12: no free row; stays as C2 (one date line, AI button kept D77). No accounts block, no calendar change.
Real content (one set, from `vr-almanac` for 2026-11-28, throwaway probe in qa-artifacts/C3): Saturday 28/11/2026,
lunar 20/10 (tháng 10 có 30 ngày), ngày Bính Ngọ, tháng Kỷ Hợi, năm Bính Ngọ, tiết Tiểu tuyết (began 22/11), Hoàng Đạo
Thanh Long, trực Nguy, sao Vị (tốt), xung tuổi Tý, giờ tốt Tý 23–1, Sửu 1–3, Mão 5–7, Ngọ 11–13, Thân 15–17, Dậu 17–19,
nên cúng tế, tu sửa nhỏ, kiêng leo cao, đi thuyền, đi xa, việc mạo hiểm, hỷ thần Tây Nam, tài thần Chính Đông, "Anh em như
thể tay chân." November 2026 starts on Sunday: weeks 1–7, 8–14, 15–21, 22–28, 29–30; mùng 1 tháng 10 = 9/11, rằm = 23/11.

### Visible assumptions (default, change = one constant)
1. Weeks start on Thứ hai (D91; CN last, in the danger colour). Chủ-nhật-first is the alternative.
2. Today is a filled chip in the `button` style (same token as the AI button: `t.button_selected`), everything else flat.
3. Mùng 1 `●` and rằm `○` marked by glyph and `warn` colour (never colour alone).
4. Calendar text stays Vietnamese (as C2); accounts strings go through the D55 catalog (en/vi).
5. Placement moves: calendar to the free LEFT-bottom region at 120 columns (it is the larger free area; the right column keeps the meters and gets
   the accounts block). At 80x24 both stay narrow (calendar right column, accounts left bottom).

### Colour tokens (welcome `Palette`, welcome.rs:104; theme.rs)
`name` = `tab_active` bold; `text` = `t.text`; `dim` = `t.dim`; `head` = `t.info` bold (section rules, active marker);
`line` = `t.selection.bg` as foreground (rules, the one `│`); `ok` = `t.ok`; `warn` = `t.warning`; `crit` = `t.error` bold
(CN column, login needed); `button` = `t.button_selected` bold (today chip). No new token. Usage percentages use `Palette::level`
(ok below 60, warn from 60, crit from 85: same thresholds as the meters).
| Token | dark (ANSI table) | light (ANSI table) |
|---|---|---|
| text / dim | #d0d0d0 / #8a8a8a on #1e1e1e (dim 4.8:1) | #1f2328 / #808080 on #ffffff (dim 3.95:1) |
| head, ok, warn, crit | cyan #5fd7d7, green #5fd75f, yellow #d7d75f, red #ff5f5f | blue #0000d7, green #008700, #af5f00, red #af0000 (all >= 4.7:1) |
| line | #4e4e4e | #afd7ff |
| button (today) | black on #5fd7d7 | white on #0000d7 (9.5:1) |
Rendered files: `mockups/C3/<name>.dark.ans`, `.light.ans`.

### Options
All three show the whole almanac of today where rows allow, mark today, CN, mùng 1, rằm, and share the accounts block.
Divergence axes: A = one day page (no grid); B = month grid with a lunar day in every cell; C = small month beside a day page.
| Axis | A Lịch bloc | B Lịch tháng | C Bloc + tháng (recommended) |
|---|---|---|---|
| Shape | one tear-off page: big 3-row numeral, rule under the header | month table, 7 columns of 7 cells | mini month (cell 4) beside a day page (24 wide), one `│` between |
| Skeleton at 120x36 | page, 12 rows | grid 6 rows + 5 detail rows | grid + page 6 rows, 5 detail rows |
| 80x24 form | numeral + 5 lines | week strip (3 rows) + 3 lines | week strip (2 rows) + 4 lines |
| Lunar of other days | no | every cell (small, dim; mùng 1 `●`, rằm `○`) | only mùng 1 and rằm markers |
| Other days of the month | no | yes | yes |

Files (exact grids; the 120x36 and 80x24 frames are the real welcome snapshot with the new regions blitted in):
- `mockups/C3/{A,B,C}_120x36.txt` (desktop default 120x36; 120x40 = same plus rows listed below)
- `mockups/C3/{A,B,C}_80x24.txt`
- `mockups/C3/{A,B,C}_L54x12_calendar_region.txt` (calendar region 54 x 12 rows incl. rule), `accounts_R58x8_region.txt`
- every one also as `.dark.ans` and `.light.ans`

Option A at 120x36 (left region, 54 x 12):
```
LỊCH ───────────────────────────────── Tháng 11 · 2026
▀▀█ █▀█  Thứ Bảy                         Âm lịch 20/10
▄▀▀ █▀█  Tháng 11 năm 2026                            
▀▀▀ ▀▀▀  Tiết Tiểu tuyết          Hoàng Đạo Thanh Long
──────────────────────────────────────────────────────
Ngày Bính Ngọ · Tháng Kỷ Hợi · Năm Bính Ngọ           
Trực Nguy · Sao Vị Thổ Trĩ (tốt)          Xung tuổi Tý
Giờ tốt  Tý 23–1, Sửu 1–3, Mão 5–7, Ngọ 11–13,        
         Thân 15–17, Dậu 17–19                        
Nên  cúng tế, tu sửa nhỏ                              
Kiêng  leo cao, đi thuyền, đi xa, việc mạo hiểm       
“Anh em như thể tay chân.”                            
```
Option B:
```
LỊCH · Tháng 11 năm 2026 ─ nhỏ: âm lịch ● mùng 1 ○ rằm
   CN     T2     T3     T4     T5     T6     T7       
   1 23   2 24   3 25   4 26   5 27   6 28   7 29     
   8 30   9 1●  10 2   11 3   12 4   13 5   14 6      
  15 7   16 8   17 9   18 10  19 11  20 12  21 13     
  22 14  23 15○ 24 16  25 17  26 18  27 19  28 20     
  29 21  30 22                                        
Ngày Bính Ngọ · Tháng Kỷ Hợi · Năm Bính Ngọ           
Tiết Tiểu tuyết · Hoàng Đạo Thanh Long · Xung tuổi Tý 
Giờ tốt  Tý Sửu Mão Ngọ Thân Dậu                      
Nên  cúng tế, tu sửa nhỏ                              
Kiêng  leo cao, đi thuyền, đi xa, việc mạo hiểm       
```
Option C:
```
LỊCH · Tháng 11/2026 ────────────────── ● mùng 1 ○ rằm
 CN  T2  T3  T4  T5  T6  T7 │ ▀▀█ █▀█ Thứ Bảy         
  1   2   3   4   5   6   7 │ ▄▀▀ █▀█ Tháng 11 · 2026 
  8   9● 10  11  12  13  14 │ ▀▀▀ ▀▀▀ Âm lịch 20/10   
 15  16  17  18  19  20  21 │ Ngày Bính Ngọ           
 22  23○ 24  25  26  27  28 │ Tháng Kỷ Hợi            
 29  30                     │ Năm Bính Ngọ            
Tiết Tiểu tuyết · Hoàng Đạo Thanh Long · Xung tuổi Tý 
Giờ tốt  Tý 23–1, Sửu 1–3, Mão 5–7, Ngọ 11–13,        
         Thân 15–17, Dậu 17–19                        
Nên  cúng tế, tu sửa nhỏ                              
Kiêng  leo cao, đi thuyền, đi xa, việc mạo hiểm       
```
C3b accounts block, right region 58 wide, rule + up to 7 rows (4 accounts drawn, 3 free rows for more):
```
ACCOUNTS ─────────────────────────────────────────────── 4
▶ claude          5h 63% →15:00   7d 41% →Dec 3 15:00     
· claude@work     limited until 17:20                     
· codex           signed in · usage not reported          
· codex@team      login needed                            
                                                          
                                                          
                                                          
```
Narrow forms at 80x24 (36 wide): see `{A,B,C}_80x24.txt` rows 16–23; accounts left bottom: `ACCOUNTS ──── 4 · ! 2` rule and one row
for the active account; `4` = accounts, `! 2` = accounts that are limited or need login.

What each option drops (AC-18 coverage; rule = priority fit as in C2, a part that does not fit is left out, never clipped):
| | 120x36 | 80x24 | 120x40 (+4 rows) |
|---|---|---|---|
| A | everything except hướng xuất hành | date, lunar, ngày+tháng, năm Bính Ngọ in the lunar line, tiết, đạo, giờ tốt (names), trực/sao, xung | + xuất hành |
| B | no giờ hours (names only), no sao, no saying, no xuất hành | week strip + ngày/tháng, tiết, đạo, giờ (names); no trực/sao, no xung | + sao, xung, saying, xuất hành |
| C | no sao, no saying, no xuất hành | week strip + lunar/ngày, tháng/tiết, đạo+xung, giờ; no trực/sao | + sao row, saying, xuất hành |
AC-18 literal compact form at 80x24 (C2: date, ngày/tháng, tiết+đạo, giờ tốt, trực/sao, xung) is met only by A; B and C trade trực/sao
for the week strip (conflict 1).

### Rule conflicts (decisions needed or taken)
1. Density vs readability at 80x24: only 6 rows exist; a month grid needs 7+. B and C degrade to a week strip, which
   is a calendar but loses trực/sao (and xung in B). Alternative that keeps everything: shorten RECENT to free rows (conflict 5).
2. Box-drawing vs plain: no `┌┐└┘` page frame in any option (it costs 2 rows and 2 columns of the 12 and 54 that exist). A page reads as a page
   through the big numeral and one `─` divider; C uses a single `│`. Only `─ │` (already used by the screen) are drawn.
   Glyph risk: block numerals use `▀ ▄ █` (Block Elements, as in the CPU graph); `● ○ ▶ →` are East Asian ambiguous width: the build must check the window renderer
   fits them in one cell (fallback `* o > ->`).
3. Placement vs C2: the calendar leaves the right column at 120. With a multi-root folder the WORKSPACES block takes up to 5 rows of the left
   column and the free left region falls below 8 rows: fall back to the narrow calendar form in the right column and accounts to the left bottom (as 80x24).
4. Light-theme contrast: `dim` is Gray #808080 on white = 3.95:1, below 4.5:1 for text (the existing welcome already uses it for labels). B's
   lunar digits are the only data in `dim`: draw them with `text` in light, or accept for labels only. A/C use `dim` only for labels.
5. Accounts vs RECENT at 80x24: accounts need rows under RECENT. Draw = rule + the active account (1 row), others as counts; with RECENT cut to 2
   files, 2 rows. Not decided here: user/leader choice (default drawn: RECENT keeps 3, accounts 1 row).
6. EASE-3 primary action: the welcome's primary action stays the AI button; accounts rows are display only in this task (switching an account stays in the existing AI flow), so the block adds no control.
7. COMPACT is the phone pack (n-a on a terminal); its intent (no dead space, no early wrap, worst-case content) is applied: every region is filled to its measured height,
   no wrapping except the giờ tốt list (wraps by design, 2 rows).

### C3b accounts: data that exists today vs new
Read from `crates/vr-ide/src/ai/{accounts,limits,usage}.rs` (code only, no state files touched).
| Shown | Source today | Status |
|---|---|---|
| Account names, tool | `accounts::for_tool(state, "claude"/"codex")` + the default account per tool | exists |
| Active account | the account of the active AI session (`usage::account_name(tool, account)`) | exists |
| Limited until HH:MM / Dec 3 HH:MM | `limits::AccountState.limited_until` (+ `sticky`, `guessed`: a guessed reset is never shown as a time), shared file `ai-account-state` via `limits::load_state` | exists |
| Signed in (`works`) | `AccountState.works`: a validated report with session id came from the tool on that account | exists (means "worked at least once", not "signed in now") |
| 5-hour / weekly % and reset | `usage::Usage{five_hour, seven_day: Window{used_percentage, resets_at}}` from a claude session's `ai-usage/<stem>.report`; text helpers `usage::window_texts`, `reset_clock`, `usage_suffix` | exists only for an account with a LIVE claude session |
| Usage of idle claude accounts | nothing persisted per account | NEW: last-known usage per account with its time ("as of"), written when a report arrives; separate note for the leader |
| codex usage | codex reports no usage numbers (`usage::reports_usage` is claude only) | cannot exist from the tool: row says "usage not reported" |
| Login needed | a login screen sets `works=false`, but all-default entries are dropped (`limits::clean`), so "login needed" = "never used" | NEW: a tri-state (unknown / working / login needed) in `AccountState`; separate note for the leader. Until then the row says "not used yet" |
| "Connected" / reachable | no probe exists, and none is proposed (it would be a network call) | not drawn; "signed in" is the evidence we have |
The mockup uses only data that exists, plus the login-needed state (row 4, flagged NEW). The 5-hour/weekly cells of
`claude@work` are blank while limited (its live report is gone) and fill in once the NEW persisted usage exists.
States drawn: active `▶` (head), others `·`; usage `5h 63% →15:00   7d 41% →Dec 3 15:00` (percent coloured by `level`);
`limited until 17:20` (warn); `signed in · usage not reported`; `login needed` (crit). Sort: active first, then limited / login needed, then the rest.
Reset clock format is the existing one (`15:00`, `Dec 3 15:00`, local time).

### Recommendation: C
C reads as the wall calendar people know (a day page with the month beside it, as on a lịch bloc) and answers both readings of
"cuốn lịch": the month grid and today's almanac. At 120x36 it keeps ngày/tháng/năm can chi, tiết, hoàng đạo, xung, giờ hoàng đạo with hours,
nên and kiêng; only sao, saying and xuất hành wait for 40 rows. B has the best month read but loses giờ hours and kiêng detail; A keeps the whole almanac but is
one day only and the user asked for a calendar. Its 80x24 compromise (week strip, no trực/sao) is conflict 1 for the leader.

### Accessibility
No information by colour alone (CN is also the column header, mùng 1 `●`, rằm `○`, today a filled chip, limited / login needed stated in words); contrast per the table (dim in light:
conflict 4); focus: none (display only).

### Open questions (for the leader)
- Accept the placement move (calendar to the left-bottom at 120 columns)?
- Conflict 5: RECENT 3 files + 1 account row, or RECENT 2 + 2 account rows at 80x24?
- NEW data for accounts (persisted per-account usage; login-needed tri-state): separate tasks, not part of the layout build.
- Sunday-first or Monday-first.

### Changelog
- C3 (this delta): complaint, 3 options, C3b accounts.

### C3 delta: welcome calendar block, L1 declutter
User words: "màn hình lịch quá lộn xộn" (the calendar on the Welcome screen). Declutter the block; the calendar stays.
Evidence: real renders before/after in `qa-artifacts/L1/{before,after}/*.ans` (`cat` them; en/vi, dark/light, 120x36, 120x40, 80x24, 40x12).

Problems (120x36 vi unless stated):
1. Five colour roles in 12 rows: cyan lunar value, yellow moon marks and legend glyphs, green/yellow spirit, bold red Sunday column, the today chip.
2. Two vertical rules side by side: the inner `│` after the grid and the screen's own column `│`.
3. Ragged value columns: `Giờ tốt  `, `Nên  `, `Kiêng  ` start their values at three different x.
4. One row held three facts joined by `·`: `Tiết Tiểu tuyết · Thanh Long Hoàng Đạo · Xung tuổi Tý`.
5. The page had two left edges (numeral text at +8, can chi under the numeral) and a dead row when the month has 4-5 weeks.
6. Bold red numbers in the whole Sunday column weigh more than the heading that already marks it.

Chosen layout (USER-3, no option round; same structure as C, quieter):
- No inner `│`; grid and page are separated by air.
- Colour: today chip and the page numeral stay the accents; the moon marks and the legend are `dim` (the glyph itself carries the meaning); the lunar value is `text`; Sunday numbers are red but not bold; the spirit (Hoàng Đạo green / Hắc Đạo yellow) and the sao verdict are the only coloured verdicts.
- The page is 7 rows: numeral + weekday / month / lunar, then Ngày / Tháng / Năm, then the spirit line. It is always 7 rows, so a 4-5 week month has no dead row and the block is 12 rows in every month (the 120x36 left region is 12 rows).
- The Tiết row carries the clash at its right edge (`Tiết Tiểu tuyết ........ Xung tuổi Tý`), no `·` chain.
- Giờ tốt / Nên / Kiêng share a 9-cell label gutter, in both the page and the strip forms.
- Strip (80x24): lunar value `text`, marks `dim`, gutter as above; its `·` joined rows stay (6 rows only, splitting them would drop facts).
Kept decisions: Monday first (decisions.md: week starts Thứ hai), CN heading and Sunday numbers in the danger colour, today chip, ● mùng 1 / ○ rằm. Changed: Sunday numbers lose bold; moon marks go from warn to dim.
Rule conflicts: density vs legibility: the unified label column costs up to 2 columns of value width in the strip (36 wide); nothing was dropped at 80x24, 120x36 or 120x40. Dim marks are 4.5:1 on the light theme through the welcome's own `welcome_dim` (#767676).
Needed from welcome.rs: none (block height at 120x36 unchanged: `page_reserve` stays 12).
