# C1 Almanac engine (crate vr-almanac)

Task: new crate `crates/vr-almanac` — Vietnamese lunar calendar (HND algorithm, UTC+7) and almanac data (AC-18 engine, D53, D54).

## Progress
- 2026-11-28 13:33:38 read brief, D53/D54, AC-18, BASE §3, COST §7, profile guard line
- 2026-11-28 13:42:01 sources gathered (HKO conversion tables, vi.wikipedia Tết table, en.wikipedia Vietnamese calendar, xemlicham.com / baohatinh.vn day pages) — see Sources
- 2026-11-28 13:48:11 crate skeleton (types, tables, sayings) + tests written; RED: cargo test -p vr-almanac → almanac.rs 1 passed 13 failed (panics "not yet implemented" in astro stubs); log qa-artifacts/C1/red.log
- 2026-11-28 13:50:13 GREEN after astro implementation; run1 found 2 issues: wrong test row 2020-12-15 (VN month 11 starts 2020-12-14, new moon 23:14 UTC+7) and day 0 for 2054-05-07 (mean-lunation estimate off by one, also in HND reference code) — fixed month_start; run2 all green
- 2026-11-28 13:51:12 clippy -p vr-almanac fixed (3 lints in tests), rustfmt on crate files only; mutation red-proof on tables.rs (3 tests failed, restored, cmp identical); guard started as background task
- 2026-11-28 14:05 guard passed (fmt, workspace clippy, workspace build exit 0); related-tests and guard-line checked; notes complete

## Files changed
- `crates/vr-almanac/Cargo.toml` (new; no dependencies)
- `crates/vr-almanac/src/lib.rs` — `Almanac`, `Day`, `Hour`, `YEAR_RANGE`, day assembly
- `crates/vr-almanac/src/astro.rs` — Hồ Ngọc Đức conversion (`jd_from_date`, `jd_to_date`, `solar_to_lunar`, `lunar_to_solar`, `lunar_month_days`, `solar_term_index[_at_start]`, `VIETNAM_TZ`)
- `crates/vr-almanac/src/cycle.rs` — `Stem`, `Branch`, `CanChi` (Display "Giáp Tý"), `Weekday`
- `crates/vr-almanac/src/tables.rs` — `SolarTerm`, `Spirit` (12 hoàng/hắc đạo spirits), `Officer` (12 trực + nên/kiêng), `Mansion` (28 tú), `Direction` (hỷ thần / tài thần)
- `crates/vr-almanac/src/sayings.rs` — `SAYINGS` (567 folk sayings), `for_jdn`
- `crates/vr-almanac/tests/lunar.rs`, `crates/vr-almanac/tests/almanac.rs` (new)
- `Cargo.toml` — workspace member `crates/vr-almanac`; `Cargo.lock` — the new package entry (4 lines, no new dependency)
- `.ai-dev-team/capabilities.md` — `## vr-almanac` lines
- Edit methods: Write for new files (astro.rs stub rewritten once by Write when the implementation replaced the `todo!()` stubs — file created in this task), Edit tool, `perl -pi`/`perl -ni` for small substitutions (sayings dedupe, clippy fixes, member line), `rustfmt` on the crate's own files only.

## API (for C2)
```rust
let day = vr_almanac::Almanac::for_date(2025, 1, 1);      // panics on invalid date / year outside 1800..=2199
let day = vr_almanac::Almanac::try_for_date(y, m, d);      // Option<Day>
day.weekday.name()                 // "Thứ tư"
day.lunar                          // LunarDate { year: 2024, month: 12, day: 2, leap: false }
day.lunar_month_days               // 29 | 30
day.year_can_chi / month_can_chi / day_can_chi  // Display: "Giáp Thìn", "Đinh Sửu", "Canh Ngọ"
day.hours[i]                       // Hour { can_chi, start, end, spirit }, i = 0 (Tý 23–1) .. 11 (Hợi 21–23)
day.auspicious_hours()             // the 6 giờ hoàng đạo
day.solar_term.name(), day.solar_term_starts       // "Đông chí", false
day.spirit.label(), day.is_hoang_dao()             // "Thiên Lao Hắc Đạo", false
day.officer.name(), day.good_for(), day.avoid()    // "Phá", [..], [..]
day.clashing_branch.name()         // "Tý" (tuổi xung)
day.mansion.name() / full_name() / is_auspicious() // "Sâm" / "Sâm Thủy Viên" / true
day.joy_god.name(), day.wealth_god.name()          // "Tây Bắc", "Tây Nam"
day.saying                         // &'static str
```
Pure: no I/O, no clock, no dependency. The caller passes today's date (C2 decides the local date).

## Rule sets used
- Lunar calendar: Hồ Ngọc Đức's algorithm (Meeus new-moon series + sun longitude; month 11 holds the winter solstice; in a 13-month year the first month without a major term is leap), time zone UTC+7 for all years as the brief says (note: before 1967/1975 Vietnamese calendars printed in the North/South used UTC+8, so a few pre-1968 dates in historical Vietnamese prints can differ by one day; the test rows before 1968 are chosen where UTC+7 and UTC+8 agree, proved by `hko_rows_agree_in_both_time_zones`).
- Deviation from the reference code: HND's `convertSolar2Lunar` picks the month start from a mean-lunation estimate with one fallback; for 2054-05-07 the true new moon falls a day after the estimate's start and the reference returns lunar day 0. `astro::month_start` steps the lunation index until the day lies in the month. Found by `every_day_of_two_centuries_round_trips` (red in run1.log, green after).
- Can chi: day stem `(jdn+9)%10`, branch `(jdn+1)%12`; year by lunar year (Tết, not Lập xuân); month stem `(year*12+month+3)%10`, branch `(month+1)%12`, a leap month takes the can chi of the month it repeats; hour stems: Tý hour of Giáp/Kỷ days is Giáp Tý (then +1 per hour).
- Ngày hoàng đạo / hắc đạo: twelve spirits (Thanh Long, Minh Đường, Thiên Hình, Chu Tước, Kim Quỹ, Kim Đường, Bạch Hổ, Ngọc Đường, Thiên Lao, Huyền Vũ, Tư Mệnh, Câu Trận; hoàng đạo = Thanh Long, Minh Đường, Kim Quỹ, Kim Đường, Ngọc Đường, Tư Mệnh); Thanh Long starts on branch `2*g+8` where g = branch of the lunar month (leap month = the month it repeats) — the rhyme "tháng giêng, bảy: Tý; hai, tám: Dần; …". Matches xemlicham.com spirits for 7 dates.
- Giờ hoàng đạo: same twelve spirits with g = day branch ("Dần Thân gia Tý, Mão Dậu gia Dần, Thìn Tuất gia Thìn, Tỵ Hợi gia Ngọ, Tý Ngọ gia Thân, Sửu Mùi gia Tuất").
- 12 trực: Kiến on the day whose branch equals the branch of the solar month; solar months start at the "tiết" terms (Lập xuân opens Dần), taken at the end of the day, so the officer repeats on the day a tiết begins (12 repeats a year, tested). Matches xemlicham.com (Phá on 2025-01-01, Trừ on both 2025-02-02 and 02-03 around Lập xuân). Note: baohatinh.vn uses the lunar month for trực (Chấp on 2025-01-01) — the classical solar-term rule was chosen.
- Nên / kiêng: per trực, a short traditional list (`tables.rs` OFFICERS).
- Tuổi xung: lục xung — the branch opposite the day branch (Tý–Ngọ, Sửu–Mùi, Dần–Thân, Mão–Dậu, Thìn–Tuất, Tỵ–Hợi).
- Nhị thập bát tú: unbroken 28-day cycle, index `(jdn+11) % 28` (0 = Giác, always a Thursday); anchored on almanac pages (Giác 2025-02-06, Sâm 2025-01-01, Liễu 2025-02-01 and 5 more). Cát/hung per the common Vietnamese list.
- Xuất hành: hỷ thần Giáp Kỷ Đông Bắc, Ất Canh Tây Bắc, Bính Tân Tây Nam, Đinh Nhâm Chính Nam, Mậu Quý Đông Nam; tài thần Giáp Ất Đông Nam, Bính Đinh Chính Đông, Mậu Kỷ Chính Nam, Canh Tân Tây Nam, Nhâm Quý Chính Tây (the table xemlicham.com prints; checked on 7 days). baohatinh.vn prints "Tây" for hỷ thần on Canh/Tân days — the traditional table above (xemlicham) was kept.
- Tiết khí: the term in force at the end of the day (sun longitude at the following local midnight), so the day a term begins shows it, with `solar_term_starts`.
- Saying: `SAYINGS[jdn % len]` — deterministic, consecutive days walk the list, no repeat within 567 days.

## Sources
- HKO — Hong Kong Observatory, "Gregorian–Lunar Calendar Conversion Table", yearly text files `https://www.hko.gov.hk/en/gts/time/calendar/text/files/T{year}e.txt` for 1901, 1910, 1930, 1950, 1968, 1984, 1985, 2007, 2017, 2020, 2023, 2025, 2030, 2033, 2050, 2075, 2100 (Chinese calendar, UTC+8; used only where UTC+7 agrees).
- VIWIKI — vi.wikipedia.org "Tết Nguyên Đán": table of Tết dates in Hà Nội time (1985, 1990, 2000–2010, 2012, 2015, 2017, 2020–2028, 2030, 2033, 2034, 2040, 2050–2090 rows used) and the note that the North kept Tết Mậu Thân on 29 Jan 1968, the South on 30 Jan.
- ENWIKI — en.wikipedia.org "Vietnamese calendar": Tết 1985 on 21 Jan 1985 vs Chinese 20 Feb 1985; Vietnamese leap month 21 Mar – 19 Apr 1985; UTC+8 → UTC+7 switch (North 1967, South 1975).
- NASA eclipse catalogue: total solar eclipse 2020-12-14 ~16:14 UTC (new moon 23:14 in Hà Nội → Vietnamese month 11 starts 2020-12-14, one day before HKO).
- ALMANAC — day pages of xemlicham.com (2025-01-01, 2025-02-02, 03, 04, 06, 08, 09) and baohatinh.vn (2025-01-01, 2025-02-01): can chi, hour can chi, giờ hoàng đạo, trực, sao, hỷ thần / tài thần, hắc đạo spirit, tiết khí.
- Equinoxes/solstices 2024 (astronomical, UTC+7): 20 Mar, 21 Jun, 22 Sep, 21 Dec.
- Fetched with the WebFetch tool's own client (no custom User-Agent); `informatik.uni-leipzig.de/~duc/amlich` (HND's own site) answered 404, so his tables could not be used directly.
- Sayings: tục ngữ, thành ngữ and ca dao from anonymous Vietnamese oral tradition (folk/traditional, public domain), written from common knowledge; no attributed modern text (lines from Truyện Kiều, Nguyễn Bá Học and modern slogans were deliberately left out, as were doubtful items).

## Tests (crates/vr-almanac/tests)
| Test | What | Source |
|---|---|---|
| lunar.rs `vietnamese_lunar_dates_match_hko_rows` | 53 dates 1901–2100 (month starts, last days of leap months, 30-day months) solar→lunar, lunar→solar, `Almanac::for_date` | HKO |
| lunar.rs `hko_rows_agree_in_both_time_zones` | same 53 rows in UTC+8 equal HKO (proves the source applies to UTC+7) | HKO |
| lunar.rs `vietnamese_only_rows_match` | 11 VN-only rows: 1968 Tết, 1984-12-22, 1985 Tết + leap 2nd month, 2007/2030 Tết, 2020-12-14, 2025-01-01, 2025-02-01 | VIWIKI, ENWIKI, NASA, ALMANAC |
| lunar.rs `table_has_at_least_forty_dates_from_1900_to_2100` | 64 rows, 1901..2100 | — |
| lunar.rs `leap_months_2020_2023_2025` | leap 4/2020, 2/2023, 6/2025; month lengths 29/30 | HKO, ENWIKI |
| lunar.rs `tet_dates` | 33 Tết dates; eve is month 12 of the previous year | VIWIKI, ENWIKI |
| lunar.rs `vietnamese_and_chinese_new_year_differ` | 1968, 1985, 2007, 2030: VN Tết in UTC+7, Chinese New Year in UTC+8 = HKO | VIWIKI, ENWIKI, HKO |
| lunar.rs `year_can_chi_follows_the_lunar_year` | Mậu Thân 1968, Ất Sửu 1985, Đinh Hợi 2007, Canh Tuất 2030, Bính Ngọ 2026, Đinh Mùi 2027, Giáp Thìn (2025-01-01) | VIWIKI, ALMANAC |
| lunar.rs `lunar_to_solar_rejects_missing_dates` | wrong leap month, day 30 of a 29-day month, leap flag in a common year | — |
| lunar.rs `every_day_of_two_centuries_round_trips` | every day 1900-01-31..2100-12-31: jd round trip, lunar→solar round trip, days advance by one | — |
| almanac.rs `day_2025_01_01_matches_published_almanacs` | weekday, can chi d/m/y, Thiên Lao Hắc Đạo, Phá, Sâm, hỷ/tài thần, Đông chí, xung Tý, hour can chi of the 6 good hours | ALMANAC |
| almanac.rs `day_2025_02_01_matches_published_almanac` | Tân Sửu / Mậu Dần / Ất Tỵ, Liễu, tài thần, good hours with stems | ALMANAC |
| almanac.rs `early_february_2025_matches_published_almanac` | 6 days: can chi, spirit, trực, sao, hỷ/tài thần, tiết khí, Lập xuân start | ALMANAC |
| almanac.rs `auspicious_hours_for_each_day_branch` | all 12 day branches → 6 hours; spirits in order | rhyme + ALMANAC |
| almanac.rs `hour_stems_start_from_the_day_stem` | hour stems | traditional rule |
| almanac.rs `day_spirit_follows_the_lunar_month_and_officer_the_solar_month` | leap month uses base month | rule |
| almanac.rs `officer_repeats_on_the_day_a_solar_month_starts` | 12 repeats in 2025, only on tiết days | rule |
| almanac.rs `equinoxes_and_solstices_2024` | 4 terms start on the astronomical dates | astronomy |
| almanac.rs `good_and_bad_lists_come_from_the_officer`, `clashing_age_is_the_opposite_branch`, `mansion_cycle_is_tied_to_the_week` | rules | rule |
| almanac.rs `sayings_are_many_unique_and_chosen_by_date` | ≥365, unique, deterministic, 365 distinct days | — |
| almanac.rs `invalid_dates_are_rejected`, `for_date_panics_on_invalid_input` | input validation at the boundary | — |

## Red → green
- RED (`qa-artifacts/C1/red.log`): tests written against the skeleton with `todo!()` astro functions — `cargo test -p vr-almanac`: `test result: FAILED. 1 passed; 13 failed` (almanac.rs; every failure "not yet implemented").
- run1 (`qa-artifacts/C1/run1.log`) after the implementation: almanac.rs 14 passed; lunar.rs 8 passed 2 failed — `left: LunarDate { year: 2020, month: 11, day: 2 } right: … day: 1` (my test row: the Vietnamese month starts a day before HKO's; row replaced by 2020-11-15 and a VN-only row 2020-12-14 with the NASA source) and `LunarDate { year: 2054, month: 4, day: 0 }` (code defect, fixed in `month_start`).
- run2 (`qa-artifacts/C1/run2.log`): all green.
- Mutation (BASE-51) on `crates/vr-almanac/src/tables.rs` (officer offset +1, tài thần Mậu/Kỷ → North): copied to `qa-artifacts/C1/tables.rs.orig`, `cargo test -p vr-almanac --test almanac` → `3 failed` (day_2025_01_01…, early_february_2025…, good_and_bad_lists…); restored with `cp`; `cmp crates/vr-almanac/src/tables.rs qa-artifacts/C1/tables.rs.orig` → identical (no output, exit 0).

## Final runs
`cargo test -p vr-almanac`:
```
     Running tests/almanac.rs
test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
     Running tests/lunar.rs
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.94s
```
`cargo clippy -p vr-almanac --all-targets -- -D warnings`:
```
    Checking vr-almanac v0.1.0 (…/crates/vr-almanac)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.53s
```

## Guard (BASE-25), run on the final code, each part through run-heavy.sh (`qa-artifacts/C1/guard.sh`, log `qa-artifacts/C1/guard.log`)
guard: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`
- `$TEAM_BIN/run-heavy.sh cargo fmt --all --check` → no output, `FMT_OK`
- `$TEAM_BIN/run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile … in 3m 33s`, `CLIPPY_OK`
- `$TEAM_BIN/run-heavy.sh cargo build --workspace` (the profile maps a root `Cargo.toml` change to it) → `Finished dev profile … in 2m 54s`, `BUILD_OK`; `exit=0`
- `rule-checks.sh guard-line` on these notes → `BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`

## Related set (COST-10)
`rule-checks.sh related-tests C1` → `crates/vr-almanac/tests/{almanac,lunar}.rs` (run, green) plus 9 files in vr-config, vr-syntax and vr-ide (config.rs, registry.rs, welcome_tests.rs, ai_changes_view_tests.rs, 5 snapshots). They match only on generic file stems (`cycle`, `lib`, `tables`, `Cargo`); `grep -l "vr_almanac\|vr-almanac\|sayings\|astro"` over them finds nothing (exit 1). None of their code changed and the workspace clippy and build passed, so they were not run.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| lunar calendar / can chi / almanac tables | `.ai-dev-team/capabilities.md`, name search for lunar/almanac in `crates` | new: nothing existed; crate added to capabilities.md |
| date arithmetic (JDN, weekday) | workspace deps (no chrono/time) | new: integer JDN functions in `astro.rs`, so no new dependency is needed (BASE-8) |

## Out-of-scope notes
- Historical prints before 1967 (North) / 1975 (South) used UTC+8. The engine uses UTC+7 everywhere, as the brief says. C2 or the spec may want to mention this if dates before 1968 are ever shown.
- Almanac sites disagree on trực (solar vs lunar month) and on hỷ thần for some stems. The rules chosen are listed above; changing them is a product decision.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | working-tree status: only `Cargo.toml`, `Cargo.lock`, new `crates/vr-almanac/`, team files (`.ai-dev-team/capabilities.md`, these notes); no vr-ide change |
| BASE-2 | pass | `Almanac::for_date(y, m, d) -> Day` as in the brief (`crates/vr-almanac/src/lib.rs`); `try_for_date -> Option<Day>` added beside it, given signature unchanged |
| BASE-3 | pass | tests written first against `todo!()` stubs: red.log `1 passed; 13 failed`; run1 caught the 2054 defect; tables mutation → 3 failed (Red → green section) |
| BASE-4 | pass | Final runs + Guard sections (trimmed output) |
| BASE-5 | pass | guard parts and workspace build through `run-heavy.sh` (guard.sh); the crate's own test/clippy runs are light (one crate, ~1 s); nothing left running |
| BASE-6 | pass | code and comments in English; Vietnamese only in data strings (names, nên/kiêng, sayings), as the brief allows |
| BASE-8 | pass | `crates/vr-almanac/Cargo.toml` `[dependencies]` empty; Cargo.lock only adds the `vr-almanac` package entry |
| BASE-9 | pass | input checked at the boundary: `try_for_date` rejects bad month/day/29 Feb/year outside `YEAR_RANGE` (`invalid_dates_are_rejected`); `lunar_to_solar` rejects lunar dates that do not exist (`lunar_to_solar_rejects_missing_dates`); no I/O, no secrets |
| BASE-10 | pass | only `cargo test -p vr-almanac` + the guard; no whole-suite run |
| BASE-11 | pass | no stash/checkout/restore/reset; mutation undone by cp from `qa-artifacts/C1/tables.rs.orig` |
| BASE-14 | pass | guard ran as one background task (b4t77g6me); turn ended and resumed on its notification; no polling |
| BASE-15 | pass | my only background task b4t77g6me finished on its own; nothing stopped by name |
| BASE-16 | pass | Reuse table; `## vr-almanac` added to capabilities.md |
| BASE-17 | pass | no SDK/tool installed; nothing written to `$TEAM_TOOLS` |
| BASE-18 | pass | no sub-agents started |
| BASE-19 | pass | Progress section, times from `date` |
| BASE-22 | pass | crate name `vr-almanac` and path `crates/vr-almanac` match `vr-core`, `vr-window`, …; member line appended to the same `members` list |
| BASE-24 | pass | no add/commit/stash; changes are unstaged/untracked only |
| BASE-25 | pass | Guard section; guard-line check ok |
| BASE-32 | pass | D53 (lunar date, can chi, tiết khí, hoàng/hắc đạo, giờ hoàng đạo, tuổi xung, nên/kiêng, saying, offline traditional tables) and D54 (good/bad day, ruling star, clashing age, travel direction, nothing personal) are all in `Day`; no personal input |
| BASE-34 | pass | `BLOCKED-STEP: fetch HND tables — informatik.uni-leipzig.de/~duc/amlich answered 404`; switched to HKO/Wikipedia/almanac pages through WebFetch's default client; no faked User-Agent, no unofficial endpoint |
| BASE-38 | pass | `rustfmt --edition 2024` only on `crates/vr-almanac/src/*.rs` and `tests/*.rs` |
| BASE-45 | pass | AC-18 in `.ai-dev-team/workspace/01_spec.md` covers the brief's engine part (D53, D54) |
| BASE-46 | pass | final test, clippy and guard ran after the last code change (the tables.rs restore, cmp identical) |
| BASE-51 | pass | `cp crates/vr-almanac/src/tables.rs qa-artifacts/C1/tables.rs.orig` → mutate → test (3 failed) → `cp` back → `cmp crates/vr-almanac/src/tables.rs qa-artifacts/C1/tables.rs.orig` → identical |
| COST-1 | pass | heavy commands through run-heavy.sh; related run named `-p vr-almanac` |
| COST-3 | pass | no sleep/poll; background task + notification |
| COST-8 | pass | Write for new files, Edit, `perl -pi/-ni` for small substitutions, no python heredocs; methods listed under Files changed |
| COST-9 | pass | nothing left running (b4t77g6me completed, exit 0) |
| COST-10 | pass | Related set section |
| COST-13 | pass | throwaway files only under `.ai-dev-team/workspace/qa-artifacts/C1/` (guard.sh, logs, tables.rs.orig) |
| COST-16 | pass | test/guard output in logs under `qa-artifacts/C1/`; only summary lines read |
| AC-18 (engine) | pass | lunar conversion matches published tables 1901–2100, incl. leap months and Tết (lunar.rs, 10 tests); almanac fields checked (almanac.rs, 14 tests); offline and pure. Rendering at 80x24 / 40x12 is C2's job |

n-a: BASE-7 (no commit in this task) · BASE-12, BASE-13 (nothing written outside this worktree, no untracked file deleted, no shared environment) · BASE-20 (nothing removed) · BASE-21 (no secrets handled) · BASE-23 (one entry path: the library call `for_date`/`try_for_date`, both tested) · BASE-26 (not a rewrite) · BASE-27, BASE-30 (tests write no shared data) · BASE-28 (no third-party code changed) · BASE-29, BASE-40, BASE-41 (no browser session, outward write or sign-in) · BASE-31 (no containers) · BASE-33 (relies on no other system's state) · BASE-35 (USER-1..6 cover keys, mockups and system settings, none of which a library engine touches) · BASE-36 (library inside vr-ide's scope, D53) · BASE-37 (not a runtime defect fix) · BASE-39 (no schema) · BASE-42 (no test settings changed) · BASE-43 (no access rules) · BASE-44 (no fake adapter; library) · BASE-47 (new values, no existing readers) · BASE-48 (no machine state claimed) · BASE-49 (no program run by guesswork; run-heavy.sh and rule-checks.sh usage read from their source headers) · BASE-50 (developer, not verifier) · COST-2, COST-6, COST-7, COST-21 (developer role; no UI checks, audits or browser) · COST-4, COST-18 (no full suite) · COST-5 (no browser, server or emulator started) · COST-11 (no e2e) · COST-12, COST-14 (leader / CI only) · COST-15, COST-17 (no goldens or snapshots changed) · COST-19, COST-20 (no qc check set; first round)

## Quick pass 1
Leader findings (review APPROVED, QC_PASS), 2026-11-28 14:12:
1. YEAR_RANGE wider than the tests pinned — **fixed, range kept at 1800..=2199**. `every_day_of_two_centuries_round_trips` became `every_day_of_the_supported_range_round_trips` (`crates/vr-almanac/tests/lunar.rs`). It now walks every day from 1800-01-01 to 2199-12-31 and also checks that each new month is the next number or the leap repeat of the same number. The `YEAR_RANGE` doc (`crates/vr-almanac/src/lib.rs`) says that only 1901–2100 is checked against published tables, and that 1800–1900 and 2101–2199 are self-consistent but not checked against a source.
2. Month 11 must hold the winter solstice — **fixed**. New test `month_11_holds_the_winter_solstice_in_every_year` covers every year 1800–2199. It finds the Đông chí start day in December, then checks: 1/11 (non-leap) starts 0..30 days before it, the solstice falls inside that month, and `solar_to_lunar` of the solstice day gives month 11 (non-leap) of the same year. Red proof: `cp crates/vr-almanac/src/astro.rs qa-artifacts/C1/astro.rs.orig`, then mutate `lunar_month_11` (`>= 9` → `>= 12`, so the earlier new moon is never taken) → `1802: month 11 starts 1802-12-25, solstice is -3 days later`, `test result: FAILED. 0 passed; 1 failed` (`qa-artifacts/C1/qp1-mutation.log`). Restored with `cp`; `cmp crates/vr-almanac/src/astro.rs qa-artifacts/C1/astro.rs.orig` → identical.
3. "Yêu nước thương nòi." (modern slogan) — **fixed**. Replaced in `crates/vr-almanac/src/sayings.rs` by the folk weather saying "Mưa chẳng qua ngọ, gió chẳng qua mùi." The uniqueness test still passes; the count stays 567.

Edit methods: Edit tool; `rustfmt --edition 2024` on `tests/lunar.rs`, `src/lib.rs`, `src/sayings.rs` only.

`cargo test -p vr-almanac` (`qa-artifacts/C1/qp1-test.log`):
```
     Running tests/almanac.rs
test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
     Running tests/lunar.rs
test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.40s
```
`cargo clippy -p vr-almanac --all-targets -- -D warnings` → `Finished dev profile … in 1.16s`, no warnings.

Guard (`qa-artifacts/C1/guard.sh`, log `qa-artifacts/C1/qp1-guard.log`), each part through run-heavy.sh, run as background task b6dajqeb0:
guard: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`
- `$TEAM_BIN/run-heavy.sh cargo fmt --all --check` → `FMT_OK`
- `$TEAM_BIN/run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → `Finished … in 1.70s`, `CLIPPY_OK`
- `$TEAM_BIN/run-heavy.sh cargo build --workspace` → `BUILD_OK`; `exit=0`

Rows changed by this round: BASE-3 (new test seen red by mutation), BASE-4 and BASE-25 (the output above), BASE-51 (astro.rs copy, restore and cmp above), AC-18 (lunar.rs now has 11 tests). Every other row is unchanged. Nothing left running (b6dajqeb0 completed, exit 0).
