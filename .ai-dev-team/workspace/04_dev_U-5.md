# U-5 — welcome almanac stays Vietnamese in en

## Change
- `crates/vr-ide/src/i18n/en.toml`: the six calendar values (`cal_weekdays`, `cal_new`, `cal_full`, `cal_month`, `cal_solar`, `cal_lunar`) now equal vi.toml's (T2..CN, trăng non, trăng tròn, Tháng {m} · {y}, Dương lịch, Âm lịch). Comment points at D226.
- `crates/vr-ide/src/ui/welcome_calendar.rs`: compact date line uses `weekday_title` ("Thứ Tư", was "Thứ tư"). Hero weekday and can-chi labels were already fixed Vietnamese.
- `crates/vr-ide/src/ui/tests/welcome_tests.rs`: expectations only (en branches collapsed to the Vietnamese text).

## Keys removed
None. Chosen: one key set, en values Vietnamese (smaller change: zero code plumbing change, no key deletion across en/vi/parity; a removal would have meant replacing six `i18n::t` calls with literals). Trade-off: en/vi values can drift; the toml comment says they mirror.

## Snapshots / tests expected to change (not run, USER-20)
- All `welcome_cal_*_en_*` snapshots (nov2026 40x12/80x24/120x36/120x40, feb2027, multi_root, five_workspaces) and any en welcome snapshot showing the card: `welcome_w1_en_*`, `welcome_80x24/120x40`-family only if en (default lang) — Solar/Lunar/Mo..Su/new moon/Month text.
- Compact date line, every lang: " Thứ tư 01/01/2025" -> " Thứ Tư ..." in `welcome_40x12`, `welcome_no_folder_40x12`, `welcome_multi_root_40x12`, `welcome_cal_nov2026_{vi,en}_40x12` ("Thứ Bảy"), `i18n_view_tests__welcome_vi_40x12`, `welcome_no_folder_vi_40x12`, `welcome_compact_disk_cleanup_50x24` and other compact-form snapshots.
- Tests with edited expectations: calendar compact 80x24, 120x40 priority, day change, 28-wide strip, five workspaces, week-head position (`starts_with("T2")`), w1 hero rows, legend, hero lunar.

## Check
`rustfmt --edition 2024 --check` on the two .rs files: clean. `run-heavy.sh cargo check --workspace --all-targets`: Finished, no warnings.

## Rule compliance
| Rule | Status |
|---|---|
| BASE-11 | pass |
| BASE-24 | pass |
| COST-8 | pass |
| USER-20 | pass |
| D177 | pass |
| D226 | pass |

## Snapshots

Accepted 94 of 94 GATE-U5 snapshots (each changed rendered line is one of the allowed substitutions; one Solar line is truncated by column width in slash_list_120x40, accepted). Rejected: none. `assertion_line:` headers dropped.
