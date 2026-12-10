# N8 notes: test sweep and snapshots after removing the AI tools

## Progress
Items 1-4 done; item 5 (the one `INSTA_UPDATE=always cargo test -p vr-ide` run) done. Log: `.ai-dev-team/workspace/qa-artifacts/N8/test.log`.
The run stopped at the `--lib` target (14 failed, 1797 passed), so the integration tests (`tests/*.rs`, remote_guard) did NOT run.

## Files changed
- `crates/vr-ide/src/i18n/en.toml`, `vi.toml`: `unknown_context` lists editor, explorer, palette, terminal; the double blank line before `[rconnect]` removed in both. Scan of every key against the literal call sites: no unused key, no vi key missing from en.
- `crates/vr-ide/src/lib.rs`: duplicate `#[cfg(test)]` removed.
- `crates/vr-config/tests/config.rs`: double blank line before the D203 doc comment.
- `crates/vr-ide/src/cli.rs`: comment of `AI_ROOTS_HOOK` now says it is a retired hook.
- `crates/vr-ide/src/commands/slash.rs`: "accounts folder" -> "private folder" (comment).
- `crates/vr-ide/src/place_audit_tests.rs`: three stray `// local-only (SEC-O13)` comment lines removed; the `links.rs` `local-state` row comment reworded.
- `crates/vr-ide/src/links.rs`: `// place: local-state (...)` marker above `Command::new(program)` in `opener_command` (the audit failed on that unmarked line; the row `links.rs local-state 1` had no marker line). NOT verified by a run (no second run allowed).
- 70 `.snap` files regenerated (see below). No orphan `.snap` (every snapshot name has a literal or a format! stem in the source); audit lists: all 53 listed files/folders exist; no AI row; `remote_guard.rs` has no AI case (only `claude`/`codex` as program names in a never-run list).

## Snapshots
Every changed .snap diff read: only the removed AI button / hint row ("+ AI session", "f12 AI panel"), the removed `ai.*` palette entries, and the rows shifted up by the removed row (with a row that was pushed off now showing at the bottom). `assertion_line:` metadata lines dropped by insta. No layout regression or missing non-AI text; none restored.
Snapshots NOT regenerated because their test panicked before the snapshot call (still the old content): `welcome_w1_whole_vi_120x71` and probably others of the failing tests below.

## Failed tests (not snapshot diffs)
1. `legacy::tests::a_live_vr_ide_process_is_a_window` legacy/tests.rs:990: `symlink("/bin/sh", d/vr-ide")` -> `AlreadyExists`: `state()` already creates `d/vr-ide` as the state dir. Fix: put the symlink in another name/subfolder (leftovers::WINDOW_COMM is the file name it must have, so use `d.path().join("bin")` created first).
2. `place_audit_every_audited_line_is_marked` (links.rs:732 `Command::new` unmarked) and `place_audit_marked_rows_match_the_marked_lines` (links.rs local-state: 0 marked, row 1): fixed above, to be proven by the gate.
3. Welcome tests with fixed expectations of the old layout (all in `ui/tests/welcome_tests.rs`), they need new numbers/rows (the card is 2 rows shorter, the compact welcome has 3 hint rows):
   - `calendar_nav::esc_or_a_click_off_the_card_closes_the_picker_and_does_nothing_else` :3137 `Option::unwrap()` on None
   - `calendar_nav::the_title_row_steps_the_month_and_returns_to_today_by_mouse` :2924 left true / right false (110x35 frame, card now fits differently)
   - `compact_drops_everything_but_cpu_ram_and_four_keys` :249 (frame now shows 5 hint rows incl. ctrl+q; test text mentions the old set)
   - `compact_welcome_does_not_repeat_the_root_and_shows_one_more_hint` :535 left 3 right 2
   - `the_compact_welcome_shows_one_date_line_and_keeps_the_rest` :1020 `"AI session" pushed off` (the test still names the AI row)
   - `the_grid_is_bordered_whenever_the_column_and_the_rows_fit_it` :1310 (2027,2,10) 110x32
   - `the_grid_starts_on_monday_ends_on_sunday_and_has_no_inner_divider` :1248 "the plain grid has no lines" (a 110x?? frame draws borders now: fewer rows needed)
   - `the_page_shows_whenever_the_shortest_lists_fit` :1635 "the page needs 35 rows": left 35 right 37
   - `w1_the_card_at_120x40_keeps_the_week_gaps_and_drops_from_the_bottom` :2326 left 28 right 26
   - `w1_the_strip_puts_the_moon_mark_before_the_lunar_day` :2447 "no strip week" (frame has no calendar at that size)
   - `w1_the_whole_card_shows_from_120x71` :1929 left 69 right 71
   These are old height thresholds (one row shorter now) and one test that still names "AI session"; not changed by me.

## Tests to run at the gate
Full `cargo test --workspace` (the integration targets did not run here); then re-run the 14 tests above.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-13 "vr-ide code is the primary decision maker" | pass | no decision moved to the model; edits are comments, text catalog, test tables |
| USER-20 "Rust builds never run in parallel and never per task" | pass | one queued `run-heavy.sh` test run, no other build or test |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | none named in code, comments or notes |

## Part 2
Run: `cargo test -p vr-ide --lib` with INSTA_UPDATE=always (log `qa-artifacts/N8/test2.log`): 1811 passed, 0 failed, 10 ignored.
Only snapshot change beyond the first 70: `welcome_w1_whole_vi_120x71.snap` removed (rm) and `welcome_w1_whole_vi_120x69.snap` created; its content equals the old one (diff: only the `assertion_line` metadata). No other .snap changed.

Fixes (all explained by the removed AI button/hint row: the START block is two rows shorter, so the calendar card starts on row 11 instead of 13 and the page fits from 35 rows instead of 37; compact welcome shows one more hint). No real layout regression found.
- `legacy/tests.rs` a_live_vr_ide_process_is_a_window: symlink now at `d/bin/vr-ide` (fixture only).
- `compact_drops_everything_but_cpu_ram_and_four_keys`: asserts "Open file" (shown now) instead of "+ AI session".
- `compact_welcome_does_not_repeat_the_root_and_shows_one_more_hint`: shown hints 2 -> 3.
- `the_compact_welcome_shows_one_date_line_and_keeps_the_rest`: "AI session" dropped from the kept list.
- `the_grid_is_bordered_whenever_the_column_and_the_rows_fit_it`: card start row 13 -> 11, `least = 12 + 3*weeks + 7`.
- `the_grid_starts_on_monday_ends_on_sunday_and_has_no_inner_divider`: plain-grid height 120x38 -> 120x36 (bordered from 37).
- `the_page_shows_whenever_the_shortest_lists_fit`: 37 -> 35.
- `w1_the_whole_card_shows_from_120x71` -> `..._120x69`, `W1_WHOLE_HEIGHT` 71 -> 69, "+ Phiên AI" assertion dropped.
- `w1_the_card_at_120x40_keeps_the_week_gaps...` -> `..._120x38_...` (the 26-row card with the week gaps is now reached at 38 rows; at 40 the card is 28 rows and keeps the optional blank rows).
- `w1_the_strip_puts_the_moon_mark_before_the_lunar_day`: 120x36 -> 120x34 (at 36 the page fits in the left column now, so the strip is not drawn).
- `calendar_nav::the_title_row_steps_the_month...`: sizes (110,36),(110,35) -> (110,34),(110,33), bordered iff h >= 34; same shift in the two sibling tests that use (110,35) -> (110,33) so they keep the plain-grid case.
- `calendar_nav::esc_or_a_click_off_the_card...` (:3131): the test looked for an `AddWorkspace` hit, which exists only without a folder (the welcome with a folder has no action button now); it uses the `DiskCleanup` hit (off the card) instead. Intent kept.
Integration targets (`tests/*.rs`, incl. remote_guard) were not run here; the gate runs them.
