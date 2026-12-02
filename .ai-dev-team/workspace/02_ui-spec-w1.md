# UI spec W1 — welcome calendar card (design image `inbox/welcome-calendar.png`)

Scope: `crates/vr-ide/src/ui/welcome_calendar.rs` only (plus i18n keys). The calendar keeps the two
places `welcome.rs` gives it — the left-bottom page (left column, 54 cells wide, at 110+ columns)
and the strip under the monitor (right column, 28–64 wide) — and their row budgets. No change to
`welcome.rs` is needed: the page's minimum row count does not grow (see "Rows").

## Palette (theme tokens through the welcome `Palette`)

| Image element | Token | synthwave (default dark) | dark | light |
|---|---|---|---|---|
| CALENDAR / LỊCH, Nên label | `head` (theme `info`, bold) | cyan #2de2e6 | Cyan | Blue |
| Month title, labels, lunar days, legend, proverb (italic) | `dim` | lavender #b9a6e6 | DarkGray | #767676 (243) |
| Big day number | fg = `button.bg`, bold (same colour as the today chip) | pink #ff2e97 | Cyan | Blue |
| Today cell | `button` (theme `button_selected`) | pink block, dark text | cyan block | blue block |
| CN heading and Sunday numbers, Kiêng label | `crit` (Sunday numbers not bold) | red-pink #ff6e7f | Red | Red |
| Weekday name | `text` bold | #f6eefc | terminal fg | terminal fg |
| Values (can chi, tiết, trực, hours, lists) | `text` | | | |
| Hắc đạo day, bad mansion "(xấu)" | `warn` | orange #ff9d3c | Yellow | 130 |
| Hoàng đạo day, good mansion "(tốt)" | `ok` | green | Green | 28 |
| Good-hour boxes | bg = `line` (theme selection bg), name `text` bold, hours `text` | #43296a | 239 | 153 |
| Rules, the hero's vertical rule | `line` | | | |

Every glyph keeps >= 4.5:1 in the painted themes (the existing contrast test covers the card).

## Parts, in display order, with their keep priority (1 = kept longest)

| Part | Forms (fewest rows first) | Priority |
|---|---|---|
| Header rule: `LỊCH ──── Tháng 12 · 2026` | always (strip: the label carries the date `LỊCH · Thứ Ba 01/12/2026` while the hero is not big) | — |
| Hero | page: big only (3 rows: digits · weekday / Dương lịch / Âm lịch · │ · Ngày / Tháng / Năm can chi). Strip: one lunar row `Âm lịch 23/10/2026 · Ngày Kỷ Dậu`, or the big form (3 rows, no can-chi column; Ngày joins the Âm lịch row when it fits) | 1 |
| Calendar | page: month, one row per week (`{solar:>2}{moon}{lunar:<3}`), or two rows per week (solar centred, lunar centred under it, `●1/11` on lunar day 1). Strip: week, solar row, or solar + lunar rows | 2 |
| Legend `● trăng non  ○ trăng tròn`, right-aligned | 1 row, late | 11 |
| Rule | 1 row, late | 12 |
| Tháng / Năm can chi (strip only: the page has them in the hero) | 1 row | 6 |
| Tiết / Trực | two-column row (labels at 0 and 31, values at 9 and 42), else `Tiết X · Trực Y`, else two rows | 4 |
| Ngày (spirit) / Xung tuổi | same three forms | 5 |
| Sao | `Sao  Chủy Hỏa Hầu (xấu)`, else the short name | 9 |
| Hỷ thần / Tài thần | same three forms as Tiết | 10 |
| Giờ tốt | names row; spans wrapped; label row + boxes (3 per row from 38 cells, else 2), `Tý      23–1` | 3 |
| Nên | cut to one row with `…`, or wrapped | 7 |
| Kiêng | cut, or wrapped | 8 |
| Rule + proverb (the almanac's saying of the day, chosen by the date's JDN — code decides, USER-13) | rule + wrapped italic quote, late | 13 |

Fitting (existing `fit`, USER-13: code decides): every part first gets its smallest form by
priority (a part that does not fit is left out), then the spare rows upgrade parts by priority;
late parts get rows only after every other part has its largest form. So when rows run short the
proverb, the rule and the legend go first, then Hỷ/Tài thần, Sao, Kiêng, Nên, (Tháng/Năm), Ngày,
Tiết and Giờ tốt; the grid and the hero stay. When width runs short each row first takes its
joined, then its two-row form; a value that still does not fit leaves the row out.

## Rows

Page minimum = header 1 + hero 3 + weekday head 1 + weeks + 1 almanac row = 6 + weeks (4 weeks:
10, 5: 11, 6: 12) — never more than the old 1 + max(1 + weeks, 6) + 4, so `welcome.rs`'s list
shrinking and the page/strip choice are unchanged.

## 120x40 (left page, 54 x 16, 01/12/2026, vi)

```
LỊCH ───────────────────────────────── Tháng 12 · 2026
▄█   Thứ Ba                         │ Ngày   Kỷ Dậu
 █   Dương lịch 01/12/2026          │ Tháng  Kỷ Hợi
▄█▄  Âm lịch 23/10                  │ Năm    Bính Ngọ
T2     T3     T4     T5     T6     T7     CN
       █1 23█  2 24   3 25   4 26   5 27   6 28
 7 29   8 30   9●1   10 2   11 3   12 4   13 5
14 6   15 7   16 8   17 9   18 10  19 11  20 12
21 13  22 14  23○15  24 16  25 17  26 18  27 19
28 20  29 21  30 22  31 23
Tiết     Tiểu tuyết            Trực      Khai
Ngày     Chu Tước Hắc Đạo      Xung tuổi Mão
Sao      Chủy Hỏa Hầu (xấu)
Giờ tốt  Tý Dần Mão Ngọ Mùi Dậu
Nên      khai trương, động thổ, …
Kiêng    an táng, chôn cất
```

With more rows (e.g. 120x50) the grid takes two rows per week, the hours become boxes, then
Hỷ/Tài thần, the legend, the rule and the proverb come in — the full image:

```
T2     T3     T4     T5     T6     T7     CN
      ██1███   2      3      4      5      6
      ██23██  24     25     26     27     28
  9                         ...
●1/11
Giờ tốt
 Tý         23–1  Dần         3–5  Mão         5–7     (bg-filled boxes)
 Ngọ       11–13  Mùi       13–15  Dậu       17–19
──────────────────────────────────────────────────────
“Ăn cây nào, rào cây ấy.”
```

## 80x24 / `--tui` 80x24 (right strip, 36 x 7)

```
LỊCH · Thứ Ba 01/12/2026 ──────────
Âm lịch 23/10/2026 · Ngày Kỷ Dậu
 T2   T3   T4   T5   T6   T7   CN
 30  █ 1█   2    3    4    5    6
Tiết Tiểu tuyết · Trực Khai
Chu Tước Hắc Đạo · Xung tuổi Mão
Giờ tốt  Tý Dần Mão Ngọ Mùi Dậu
```

A taller right column (e.g. several roots at 120x40) upgrades the strip: big digits with
`Thứ Ba / Dương lịch 01/12/2026 / Âm lịch 23/10 · Ngày Kỷ Dậu`, the lunar row under the week,
the boxes, then the late parts.

## Narrow and short

- 40x12 (compact): unchanged — one date line.
- Page needs 54 columns (52 minimum, unchanged) and 6 + weeks rows; else the strip.
- Strip below 28 columns: no week row; the parts that fit by priority.
- en: labels `CALENDAR`, `Month 12 · 2026`, `Solar` / `Lunar`, `Mo..Su`, legend `new moon` /
  `full moon`; the almanac terms (Tiết, Trực, Giờ tốt, Nên, Kiêng, can chi) stay Vietnamese as before.

New i18n keys: `welcome.cal_solar` (Dương lịch / Solar), `welcome.cal_lunar` (Âm lịch / Lunar).
Changed vi values: `cal_new` "trăng non", `cal_full` "trăng tròn" (the image's legend).
