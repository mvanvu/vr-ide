# Review A4a — code + design QA of the tab label (opus)

Diff: `bacb498` (worktree .claude/worktrees/a4a). Tools I had: Read, Bash (read-only git/grep/sed), Write (this file only), Skill.

## Files read
- crates/vr-ide/src/ai/limits.rs — read (plus callers: `check`, `act`, `record_limit`, `update_state`, `write`)
- crates/vr-ide/src/ai/usage.rs — read (plus `parse_window`, `UsagePoll::check`, `write_at`)
- crates/vr-ide/src/ai/switch.rs — read (plus `known_usable`, `choose`, `on_limit`, `move_on`, `wait_or_notice`, `next_after_login`)
- crates/vr-ide/src/ai/tab_menu.rs — read
- crates/vr-ide/src/event_loop.rs — read
- crates/vr-ide/src/i18n/en.toml, vi.toml — read
- crates/vr-ide/src/ui/ai_view.rs — read
- crates/vr-ide/src/ai/limits_tests.rs, ai/usage_tests.rs, ai_switch_tests.rs, ai_tests.rs, ai_account_tests.rs, ui/tests/ai_view_tests.rs — read
- 9 snapshots ai_tab_menu*/ai_usage* — read (diff lines)
- crates/vr-ide/src/ai/mod.rs `read_usage` (caller, not changed) — read

## Findings

[major] crates/vr-ide/src/ai/usage.rs:190-193 (`parse_window`) + :702 (`read_report_at`) — a reset more than a day past is dropped before `Window::at` sees it, so the used-up window stays at 100 % for good (A6, BASE-53)
Scenario: claude writes its report again (an idle run, a resumed run before its first API call) with `five_hour {used_percentage: 100, resets_at: T}` and T is more than `RESET_PAST` (24 h) ago. `parse_window(w, now)` filters `resets_at` to `now-86400..=now+35d`, so it becomes `None`. `.at(now)` then keeps a window with no reset: the tab shows `5h 100%`, the 90 % warning fires, `below_full` is false so the limit is not cleared, and `LastUsage::of` stores `{100, no reset}`. That record never rolls over, in this run or the next one. The developer's own test shows it: in `a_report_read_after_its_reset_reads_as_reset` the `late` read (NOW+86400) has `five_hour` = `window(100.0, None)` and nothing asserts it, only `seven_day`.
Fix: in `parse_window`, read a `resets_at` in the past as a reset (`used 0, resets_at None`) instead of dropping it. Only drop times too far in the future. Assert `late.five_hour == window(0.0, None)`. Optional: a stored window with no reset whose `as_of` is older than the window's length (5 h / 7 d) reads as unknown.

[major, uncertain, existed before A4a] crates/vr-ide/src/ai/switch.rs:418-423 — after "hit its limit right after the switch; not switching again" there is no D90 wait, so the session never moves on, even once the account it left resets (the A6 "had to restart by hand" symptom)
Scenario: a session on mvanvu hits its limit and switches to vufixecom. vufixecom is already limited outside vr-ide (another machine, claude.ai), so its state still reads free. The new run shows the limit within `SETTLE` (60 s) before its first report with an id. `on_limit` clears `switch.wait`, warns and returns. Nothing ever waits for mvanvu's known reset (`limited_until`). After that reset the tab sits there until the user acts. Uncertain: this only happens when real claude shows the limit before it writes a status report with a session id. SEC-29's loop guard is correct to refuse a second switch at once. A wait limited by time does not loop.
Fix: in that branch, still call `wait_or_notice` with the known resets (the account just left and the others). Or record the new account's limit and run `move_on`'s wait path without a switch. Leader's call: this task or FR-19.

Developer's A6 argument: it holds for the evidence. The state file was written at 13:40 by the pre-13:33 binary, which ran until the 13:47 restart (board 13:23 / 13:33 / 13:49). In that file `claude/mvanvu` is `{works:true}` with no limit, and `known_usable` compares `limited_until` with the wall clock. On bf4a009 no path keeps an account whose limit reset out of `choose`. The two findings above are the paths that remain. A guessed limit (`Skip::Limited(None)`) gives a notice and no wait, which D90 decided ("no known reset → notice only").

[minor] crates/vr-ide/src/ai/limits.rs:1752-1765 (`on_report`) — every change in a usage percentage now does a locked state write with `sync_all` on the UI thread
Scenario: `usage_recorded != windows` compares raw floats (`20.5` → `20.7`). Each report whose usage moved takes the lock (up to 150 ms when another window holds it), writes the file and fsyncs it. Before A4a this happened at most once per run per kind. With several busy tabs and windows this adds UI-thread fsyncs and lock contention, and a busy lock triggers the 30 s back-off for limit records too.
Fix: record when the shown (floored) percent or a reset changes, or keep the record (`keep`) and let `check`'s `flush` write it at most once a minute.

[minor] crates/vr-ide/src/ai/usage.rs:532-549 (`roll_over`) — every loop pass clones each session's `Usage` (model and id strings) to compare it
Fix: test `w.resets_at.is_some_and(|t| t <= now)` first and roll only those windows. Behaviour stays the same. Redraws happen only when a window changed, so there is no redraw storm.

[minor, UI — the user decides] crates/vr-ide/src/ui/ai_view.rs:466-519 — fit order: the narrow pair costs the active tab its `x` one fit level sooner, and wider terminals show less text than narrower ones
Seen: ai_usage_40x12 `1 claude 63/20%  2 claude@work 95%   +` (the `x` is gone, it was there before). ai_tab_menu_120x40 / 80x24 show the unlabelled `63/41%`, yet 40x12 shows the full `5h 63% wk 41%` because there the label shrinks first. Options: (a) accept; (b) a third form, the higher window only as before (` 95%`, ` 91%w`), tried before the labels shrink: the `x` comes back at 40x12, costs one more form in the fit loop; (c) inactive tabs drop their suffix before the active tab drops its `x`: keeps the `x`, but other tabs' usage is hidden sooner.

[minor] crates/vr-ide/src/ai/tab_menu.rs:182-187 — the menu's `5h` / `wk` are hard-coded English, while the tab now reads `tabs.usage_week` (vi `tuần`). In Vietnamese the tab says `tuần 41%` and its menu says `wk 41%`. Fix: use the same i18n keys in `short_usage` (existed before A4a; one line).

[minor] 04_dev_A4a.md `## Rule compliance` — no `BASE-53` row, although the board lists it. The evidence exists (`a_record_whose_reset_passed_while_closed_reads_as_reset` for a previous run, `a_reset_window_never_shows_its_stale_percent` for the same run, red proof). The COMPACT row says `pass` without naming the 40x12 `x` trade-off.

## Checks without findings
- `Window::at` / `Usage::at` / `LastUsage::at`: wall-clock unix seconds; a window with no known reset stays as it is; a clock set back is safe because the stored record is never changed in place (`at` returns a copy); `as_of` > now+60 is dropped.
- An older report that arrives late: `Record::apply` keeps `old.as_of <= u.as_of`, and `keep` holds one usage record per account while the lock is busy. Both are tested.
- Format: an old file with neither `login_needed` nor `usage` loads (tested). Older binaries drop the new fields when they write the file (acceptable).
- `clean` keeps entries that are only login-needed or only usage. `login_needed &= !works`. Login: NotWorking → Needed, a report with an id → Working. Correct.
- event_loop.rs +4: justified. `roll_over` needs a call on every pass, and read_usage only runs on a new report.
- i18n: both locales have the keys. `tuần` is measured with `width_of`. The char offsets in `Suffix.warn` are mapped to columns.
- Merge: A5 (ai/mod.rs) changes nothing this diff calls besides `state_dir`, which `limits::known` reads. No overlap with W1.

## Rule check A4a
| Rule | Result | Note |
|---|---|---|
| BASE (reviewer-checked: scope, reuse, tests for changed behaviour, red-first) | pass | red proof in red.out; reuse table; event_loop.rs extra justified |
| BASE-16 reuse | pass | `parse_window`, `Writes::load`, `short_usage` reused |
| BASE-37 real path | pass | ai_view test goes through `background_pass`; replays on the real build |
| BASE-53 stored value past its reset | fail | the stored path is right; a report whose reset is more than 24 h past still shows 100 % (major 1); row missing in the notes |
| COST | pass | scripts under qa-artifacts/A4a; snapshots regenerated once |
| COMPACT text fit | pass (minor) | nothing clips (`bar_fits` 16–80); the 40x12 `x` trade-off is filed for the user |
| D92 | pass | last usage + as_of + login tri-state stored and tested |
| USER-7 | pass | replay2 before/after with real limit wording: stale `5h 100%` before → `5h 0%` after; auto switch back on both builds |
| USER-2 | pass | terminal dumps t-final120/t-final80 |
| D79 / D89 / D90 / D94 | pass | the switch logic is unchanged; the existing gap after the settle guard is filed (major 2, uncertain) |
| BASE-50 | pass | the reviewer edited no project file |

CHANGES_REQUESTED

## Round 1 re-check

Scope: `git diff bacb498` in .claude/worktrees/a4a (17 files), notes section "Fix round 1", evidence in qa-artifacts/A4a/r1. No tests run.

### Files read
- ai/usage.rs, ai/limits.rs, ai/switch.rs (plus `wait_over`, `room`), ai/tab_menu.rs, ui/ai_view.rs, i18n/en.toml, i18n/vi.toml — read
- ai/usage_tests.rs, ai_switch_tests.rs, ai_tests.rs, ui/tests/ai_view_tests.rs — read (new and changed tests)
- 6 snapshots — read (diff lines)

### Earlier findings
1. Fixed. `parse_window` drops only resets more than 35 days ahead, and returns `Window::at(now)`, so a past reset of any age reads as 0 % with no next reset. This covers reports, `read_report_at` and the stored usage (`parse_usage` reads against `as_of`). `late.five_hour` is now asserted.
2. Fixed. The SEC-29 guard still refuses a second switch at once. `wait_after_settle` then waits as D90/D94 do.
   - Accounts are only read (`known_usable` on `Writes::load`); `accounts::hold` is never called.
   - A wait needs a reset ahead (`t > secs`), so each round lasts at least until a future reset. At its end, `wait_over` → `move_on` → `room` keeps the switch cap (3 in 30 min) and then turns auto-switch off.
   - Typing, a new pid or auto-switch off still cancel the wait.
   - So there is no loop, and the wait takes no hold. replay3 before/after shows the fix on the build.
3. Fixed. `usage_recorded` compares the whole percent and the reset of each window.
4. Fixed. `short_usage(u, names)` uses `tabs.usage_5h` / `tabs.usage_week`, with a vi test.
5. Built as D97 says (one fixed step list; the close x goes last; a tab without usage keeps S1). See the new major R1-1 below for the leader's question.
6. Fixed (BASE-53 row added).
- QC addendum: correct. `Warned.shown` keeps each 90 % warning with its reset, and `roll_over` removes it once the reset passes, also after a switch (`new_account` keeps `shown`). The list stays bounded: an entry needs a reset and goes away at it.

### New findings

[major, design — needs the user's confirmation (D97)] crates/vr-ide/src/ai/usage.rs `weekly_suffix` (used at STEPS (3,2,true), ui/ai_view.rs) — the one-window step always shows the weekly window, so the window that will cut the user off first can be the one hidden
Scenario: the 80x24 snapshot shows `2 claude@work 41%w x` while the 5-hour window is at 63 %. `weekly_suffix_shows_one_window` asserts `5h 95%, wk 41%` → ` 41%w`, with only the `!` left to hint at the 95 %. At 80x24 with three tabs the user again sees only the weekly %, which is what they complained about. Giving up more labels does not help here: at that step the inactive tabs are already number-only. The only things left to give up are the close x (kept by D97) or tabs into `+N` (hides sessions; worse).
Expected: the one-window step shows the window nearer its limit, the higher used % with the 5-hour one on a tie: ` 63%` for the 5-hour window (bare, as in the compact 5-hour-only form) or ` 91%w` / ` 91%t` for the weekly one. It warns for the window it shows; the `!` stays for a warning in the hidden one (rare once the higher window is shown). The labelled form and the compact pair are unchanged, and so is the step order. Cost: `weekly_suffix` picks `max` instead of always weekly (≈3 lines), plus one test and the 80x24 snapshot (`63% x`). This brings back the old `usage_suffix` meaning, at the narrowest step only.

[minor] crates/vr-ide/src/ui/ai_view.rs:1 — an accidental edit: `(ui-spec S1, S2)` became `(i-spec S1, S2)`. Fix: restore `ui-spec`.

[minor] crates/vr-ide/src/ai_switch_tests.rs `a_limit_right_after_the_switch_waits_for_the_left_accounts_reset` — when the fake's `3pm` reset comes before now+60 s (in the minutes before 3 pm), the test returns early and skips the resume-by-id half. Its coverage depends on the time of day. Fix: give `personal` a fixed reset far ahead (for example `e.flag` with a reset of now + 2 h, or a recorded `limited_until`) so the `work` branch always runs.

### Rule check A4a (round 1)
| Rule | Result | Note |
|---|---|---|
| BASE (scope, red first, tests for changed behaviour) | pass | red proofs r1/red-f2.out, red-addendum.out; finding fixes only plus the QC addendum |
| BASE-53 | pass | past resets of any age read as reset (report a day and 400 days late); stored record from a previous run; same run; the 90 % notice is cleared at its reset |
| D90 / D94 / SEC-29 | pass | wait after the settle guard, limited by time, under the switch cap, no hold |
| D92 | pass | written only when the shown percent or reset changes |
| D97 | pass (as decided) | the one-window step's choice is filed as R1-1 for the user |
| COMPACT text fit | pass | the step order is the same at every width (test 12–140 cols); `bar_fits` 16–80; nothing clips |
| USER-2 / USER-7 | pass | r1 t-bef/t-aft dumps; replay3 FAKE_PRELIMITED before stuck → after resumes by id on beta at its reset |
| i18n en/vi | pass | `wait_after_switch`, `usage_week_mark` in both; menu reads the keys |
| BASE-50 | pass | reviewer changed no project file |

CHANGES_REQUESTED (R1-1 only; a three-line change. If the user keeps the weekly-only step, the round is APPROVED with the two minors as a quick pass.)

## Quick pass re-check

Scope: the quick-pass changes in ai/usage.rs (`one_window_suffix`), usage_tests.rs, ai_switch_tests.rs (the settle test), ui/ai_view.rs (line 1 and the call at :442), ai_view_tests.rs, the two 80x24 snapshots; notes "## Quick pass"; qa-artifacts/A4a/qp (replay4.out, fakebin/claude). No tests run.

1. R1-1: fixed. `one_window_suffix` (usage.rs:364-374) picks the higher shown (whole) percent, the 5-hour window on a tie. The 5-hour window is bare (` 63%`), the weekly one carries its mark (` 91%w`, vi `t`). `warn` covers only the shown window. The `!` for a hidden warning is unchanged in `tab_text` (`it.warns && suffix.warn.is_none()`). Because the higher window is the one shown, a hidden window can warn only when the shown one also warns, and then the colour already tells it. The test covers 5-hour only, 5-hour higher, weekly higher, the vi mark, and a tie (63.4 vs 63 → 5-hour). Both 80x24 snapshots read `1  2 claude@work 63% x  3   +`. No other caller of the old `weekly_suffix` is left.
2. Fixed: line 1 reads `ui-spec S1, S2` again.
3. Fixed: the test sets personal's `limited_until` to now + 2 h after the switch. It asserts the wait for work's reset (`Some(reset)`) and the notice, and always runs the resume-by-id half (`--resume|ID|`). It no longer depends on the time of day.

replay4 (fake's Esc and dialog): close enough for this purpose, with one point left to check.
- What matches the real claude: the fake draws the auto-opened `/rate-limit-options` dialog the way the limits.rs header describes it (top-only rule, `What do you want to do?`, numbered choices, `Enter to confirm · Esc to cancel`) in place of the input box. It closes the dialog only on a lone Esc, and takes a typed line only once the box is back. vr-ide writes `\x1b` alone and types the prompt in a later write, after `limit_dialog` no longer sees the dialog, so a terminal app that waits briefly to tell a lone Esc from an escape sequence (ink does this) also reads it as Esc. The log order is Esc 15:22:30 → prompt 15:22:31 → the user's line answered.
- What the fake cannot prove: that real claude 2.1.332 goes back to its input box on Esc in that dialog, rather than taking a default choice or reopening the dialog. That needs an account really at its limit. It stays on QC's run on the build past a real reset (BASE-53 / USER-7), not a code finding.

### Rule check A4a (quick pass)
| Rule | Result | Note |
|---|---|---|
| D97 (amended) | pass | one-window step shows the nearer window; close x kept |
| COMPACT | pass | only the one-window step's text changed (≤ the old width: ` 63%` vs ` 41%w`) |
| D39 | pass | the `!` stays for a warning in the hidden window |
| AC-20 / USER-7 | pass | settle test always runs its resume-by-id half; replay4 on a build of the tree (claude's real Esc behaviour left to QC) |
| BASE / COST-15 | pass | only the 2 affected snapshots regenerated; related 449/0, guard 0 from the notes |
| BASE-50 | pass | reviewer changed no project file |

APPROVED
