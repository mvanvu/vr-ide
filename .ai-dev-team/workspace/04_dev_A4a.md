# A4a — last-known usage per account and the login-needed state (fe, vr-ide)

Worktree: .claude/worktrees/a4a (branch a4a-task, from master bf4a009). Goal: D92.

## Progress
- Read D92, ui-spec "C3b accounts", crates/vr-ide/src/ai/{limits,switch,usage,mod,tab_menu}.rs.
- Red: 5 unit tests in ai/limits_tests.rs, 1 new + 1 changed in ai_tests.rs; `cargo test -p vr-ide --no-run` fails with 40 errors (LastUsage, Login, known, AccountState::login/usage, Record::Usage missing).
- 13:55 Resumed by a fresh developer (brief adds A6 bug + 5h % on the tab). Previous diff read: limits.rs already has LastUsage, Login, Record::Usage, known(), on_report usage keep; tests red-proof pending compile.
- A6 evidence (read-only look at the real state file ~/.local/state/vr-ide/ai-account-state, written 13:40): `claude/mvanvu {works:true}` with no limit, `claude/vufixecom limited_until 15:10`. So at 13:40 the file already read mvanvu as free; the stale 100% came from in-memory views (tab menu `app.ai.account_usage`, the tab label's own `s.usage`) that never look at `resets_at`. The running IDE then was a pre-bf4a009 binary (restarted 13:47), whose D90 wait ran on Instant (fixed by A2). Fix here: a window whose reset passed reads as reset (0 %, next reset unknown) in every view and in the switch/limit logic; tests for 5h, weekly and a record from a previous run.
- 14:20 Progress checkpoint.
  - Item 1 (D92): code done (previous dev) + `limits::known(app)` now used by the tab menu; tests green (`last_usage_*`, `login_needed_*`, `an_old_state_file_*`, `busy_lock_keeps_*`, `ai_usage_report_keeps_*`).
  - Item 2 (A6): done. `usage::Window::at` / `Usage::at` / `LastUsage::at` (a window past its reset reads 0 %, reset unknown); intake `read_report_at` normalises; `usage::roll_over` called each pass from event_loop.rs `background_pass` (redraws when a reset passes); tab menu uses kept D92 usage as a fallback. Tests: usage_tests `a_window_past_its_reset_reads_as_reset`, `a_report_read_after_its_reset_reads_as_reset`; limits_tests `a_record_whose_reset_passed_while_closed_reads_as_reset`, `last_usage_of_a_report_past_its_reset_is_reset`; ai_switch_tests `an_account_whose_limit_reset_is_switched_to`; ai_view_tests `a_reset_window_never_shows_its_stale_percent`. Red-proof (Window::at mutated to identity): all 6 FAILED, restored with cmp. USER-7 replays done (qa-artifacts/A4a/replay.py, replay2.py, fakebin/claude): bf4a009 shows `beta 5h 100% · wk 18%` after beta's reset, this build `beta 5h 0% · wk 18%`; both builds switch back to beta by themselves -> the "no auto switch" part does not reproduce on bf4a009 (the user's run was an older binary).
  - Item 3 (tab 5h + wk): in progress. Full form ` 5h 63% wk 41%` (en wk / vi tuần, keys tabs.usage_5h/usage_week); at 80x24 the full form dropped out, so adding a compact form ` 63/41%` tried per fit level before the next level (ui/ai_view.rs tab_text `form` 0/1/2, usage::compact_suffix). Left: finish fit loop, tests for compact, regenerate snapshots once, whole crate, guard, notes tables.

## Final (14:28) — DONE
### Files changed (git diff bf4a009, worktree .claude/worktrees/a4a, uncommitted)
- crates/vr-ide/src/ai/limits.rs — D92: `LastUsage{five_hour, seven_day, as_of}` (`of` normalises a window already past its reset; `at(now)`), `Login` tri-state, `AccountState::{login_needed, usage, login()}`, stored/parsed (`usage_json`, `parse_usage` checked against `as_of`), `clean` keeps login-needed / usage-only entries, `Record::Usage` (newest wins, one kept per account while the lock is busy), `known(app)`, `on_report` keeps the usage and clears "login needed"; the "all windows below 100 %" check reads the report as it stands now.
- crates/vr-ide/src/ai/usage.rs — `Window::at`, `Usage::at` (A6), intake `read_report_at` normalises, `roll_over(app, now)`, `/ai usage` and the 90 % warning read as of now; tab suffix `Suffix`, `usage_suffix(u, names)` (` 5h 63% wk 41%`), `compact_suffix` (` 63/41%`); `parse_window` pub(super).
- crates/vr-ide/src/ai/tab_menu.rs — usage rows and account rows read as of now; account row falls back to the D92 kept usage; uses `limits::known`.
- crates/vr-ide/src/ui/ai_view.rs — both windows on the tab; fit tries the full then the compact suffix at each level before labels shrink; warning colour on the windows that warn.
- crates/vr-ide/src/event_loop.rs — calls `usage::roll_over` each pass (outside the brief's file list: needed so a reset passing redraws without a new report).
- crates/vr-ide/src/i18n/{en,vi}.toml — `tabs.usage_5h` = 5h / 5h, `tabs.usage_week` = wk / tuần.
- Tests: ai/limits_tests.rs, ai/usage_tests.rs, ai_tests.rs, ai_switch_tests.rs, ai_account_tests.rs, ai/switch.rs (struct init), ui/tests/ai_view_tests.rs; 9 snapshots ai_tab_menu*/ai_usage* regenerated once.
- Not touched: ui/welcome.rs, ai/{mod,picker,accounts,spawn}.rs.

### A6 root cause (reproduced: display part)
- Every view of a usage report printed `used_percentage` without looking at `resets_at`: the tab label (`s.usage`), the tab menu rows, the accounts' last report this run (`app.ai.account_usage`). A report is only rewritten when the tool runs, so an idle or ended run kept "100 %" forever. Fix: a window whose reset passed reads as 0 % with the next reset unknown — at intake, in each view, in the stored D92 usage, and in place each loop pass.
- "Did not switch automatically": not reproduced. The switch reads only `limited_until`, which `clean` drops at the reset (wall clock, unix seconds). The real state file (read only, written 13:40) had `claude/mvanvu {works:true}` with no limit, so a current build would have switched; the IDE then running started before the 13:33 reinstall (restarted 13:47), i.e. a pre-bf4a009 binary without A2's wall-clock fixes. Replays on bf4a009 and on this build both switch back to the reset account by themselves.

### Evidence
- Red proof: `Window::at` mutated to identity (copy in qa-artifacts/A4a/usage.rs.green, restored, `cmp` ok): FAILED a_window_past_its_reset_reads_as_reset, a_report_read_after_its_reset_reads_as_reset, last_usage_of_a_report_past_its_reset_is_reset, a_record_whose_reset_passed_while_closed_reads_as_reset, an_account_whose_limit_reset_is_switched_to (its usage asserts), a_reset_window_never_shows_its_stale_percent.
- USER-7 replays (debug build, throwaway HOME / XDG_STATE_HOME / VR_IDE_STATE_DIR under qa-artifacts/A4a/t-*, fake claude with claude 2.1.332 wording, `FAKE_RESET=70`):
  - replay2 (one run: beta limited → alpha; beta's reset passes; alpha limited): bf4a009 menu `beta 5h 100% · wk 18%` (stale) — this build `beta 5h 0% · wk 18%`; both: `[beta] start … --resume <id>` after alpha's limit (auto switch back).
  - replay (beta record stored by an earlier run, limit + both windows past reset): bf4a009 `beta no usage yet`, this build `beta 5h 0% · wk 0%`; both switch to beta.
- USER-2 terminal render of the tab (t-*/0*.txt):
  - before (bf4a009, 120x40): `│ 1 claude@alpha 18%w x`
  - after 120x40: `│ 1 claude@beta 5h 5% wk 18% x` ; after 80x24: `│ 1 claude@beta 5/18% x` (compact form; the menu explains the pair)
  - snapshots: 120x40 `1 claude  2 claude@work 63/41% x  3 codex`, 80x24 `1  2 claude@work 63/41%  3`, 40x12 full `5h 63% wk 41%`.
- Related: `cargo test -p vr-ide --lib -- <ai filters>` green; whole crate `run-heavy.sh cargo test -p vr-ide`: `test result: ok. 1511 passed; 0 failed; 7 ignored` + integration binaries ok, exit 0 (qa-artifacts/A4a/whole.out). No held load-flake failed.
- Guard `run-heavy.sh sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'`: `Finished dev profile … exit 0` (qa-artifacts/A4a/guard.out).
- Nothing left running: every background task ended; replays kill their vr-ide (ctrl+q + SIGTERM, waitpid).

### Deviations / notes
- Tab wording: user's example `5h 42% · wk 87%` shortened to ` 5h 42% wk 87%` (no dot) and ` 42/87%` when the bar is narrow; the full form at 120x40 pushed other tabs to number-only, so the compact form is tried first at each fit level.
- 40x12 with two claude tabs: the active tab's `x` gives way one level earlier than before (`1 claude 63/20%  2 claude@work 95%`).
- A reset window shows `0%`: the last known number after a reset; another machine may have used it since (the "as of" time is kept for A4b).
- Out of scope noticed: `parse_when` reads a stale clock-only reset line seen more than PAST_GRACE (1 h) late as tomorrow's; capabilities.md line for T4 still names the old `usage_suffix` signature (new line added for A4a).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| fake claude + PTY driver | capabilities.md (A2) | copied A2 repro.py → A4a/replay*.py, fakebin/claude + FAKE_RESET, FAKE_LIMIT_ON |
| usage text per account | tab_menu::short_usage, usage::window_texts | reused unchanged |
| state read with unsaved records | Writes::load | reused via limits::known |
| window validation for stored usage | usage::parse_window | made pub(super), reused |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE (process: notes, scope, reuse, red-first, related set, guard as written, formatter only on changed files, copies before mutation) | pass | this file; Reuse table; red proof above; rustfmt on the 5 changed files only; guard.out |
| BASE-14/15 | pass | long runs as background tasks; no pkill; replays end their own pid |
| BASE-37 | pass | ai_view test goes through `event_loop::background_pass` and the real tab_bar / menu render; replays on the real build |
| BASE-51 | pass | usage.rs.green copy, cp back, `cmp` → restored |
| COST-8/13/15 | pass | scripts only under qa-artifacts/A4a; snapshots regenerated once after code was final (an earlier regen before the compact form was overwritten by the final one) |
| COMPACT (text fit, terminal) | pass | a_narrow_tab_bar_keeps_both_windows_compact, bar_fits at 80/40/31/25/20/16, snapshots 120x40/80x24/40x12; phone items n-a (terminal) |
| D92 | pass | last_usage_roundtrips_and_the_newest_wins, login_needed_is_kept_and_a_report_ends_it, an_old_state_file_loads…, busy_lock_keeps_only_the_newest_usage_record, ai_usage_report_keeps_the_accounts_last_usage, ai_limit_login_screen_marks_the_account_not_working |
| USER-7 | pass | replay-*.out, replay2-*.out (before/after, exact claude 2.1.332 limit text) |
| USER-2 | pass | terminal dumps t-final120 / t-final80 / t-before2 + snapshots |
| AC-12 | pass | ai_tab_menu_lists_usage_and_accounts (snapshot), a_reset_window_never_shows_its_stale_percent |
| AC-20 | pass | an_account_whose_limit_reset_is_switched_to; replays switch back by themselves |

## Fix round 1 (fresh developer, opus; HEAD bacb498)
### Progress
- Read notes, review_A4a.md, D90/D94/D97. Findings 1-6 are the spec of this round.
- F1 done: red (parse_status_rejects_bad_id_and_oversize, a_report_read_after_its_reset_reads_as_reset FAILED: left 100/63, right 0) → parse_window drops only far-future resets and returns Window::at(now); RESET_PAST removed; resets_at_rfc3339_and_seconds reads at NOW-1. `cargo test -p vr-ide ai`: 445 passed.
- F2 code: switch.rs `wait_after_settle` (settle guard keeps refusing a second switch, then waits for the earliest known reset of its own account or of an account passed over for its limit; held nothing), shared `known_until`, `soonest_reset`, `start_wait` split out of `wait_or_notice`; i18n `ai_switch.wait_after_switch` (en/vi). Test `a_limit_right_after_the_switch_waits_for_the_left_accounts_reset`: red with the call removed (r1/red-f2.out: waits_until left None), green restored (cmp ok). Replay r1/replay3.py + r1/fakebin/claude (FAKE_PRELIMITED: limit at the first line, no report) running on the before binary (master debug build, switch.rs/limits.rs unchanged since bf4a009).
- Leader addendum (QC): stale "used 100% of its 5-hour limit" notice in the menu after the reset — look at it if inside touched files.
- F2 replay before (r1/replay3-before.out, master debug binary): beta limited → alpha (pre-limited) → after beta's reset + margin the tab still reads `claude@alpha`; fake.log: no second start until ctrl+q. Reproduced.
- F3 done: red `ai_usage_report_keeps_the_accounts_last_usage` (left 63.4, right 63.0: "same shown percent: no write") → `usage_recorded` keeps the shown (whole percent, reset) per window; green.
- F4 done: red `ai_tab_menu_account_usage_reads_the_language_in_use` → `short_usage(u, names)` with `tabs.usage_5h` / `tabs.usage_week`; green.
- Addendum done (usage.rs, switch.rs, already touched): `Warned` keeps each 90 % warning with its reset; `roll_over` removes the notice once the reset passed, also after a switch (`Warned::new_account` keeps them). Test: notice_once_at_90_percent extended; red with retain disabled (r1/red-addendum.out), restored (cmp ok).
- F5 done (D97): ui/ai_view.rs fit is one fixed step list (level, form, x): (0,lab,x) (1,lab,x) (1,pair,x) (2,pair,x) (3,pair,x) (3,weekly,x) (3,none,x) (3,none,no x), then `+N`; a tab without usage keeps ui-spec S1 (x only at levels 0-1). New form `usage::weekly_suffix` (` 41%w`, vi ` 41%t`, key `tabs.usage_week_mark`), `any_warns` (a `!` tells a warning the shown form leaves out, D39). Red: `the_usage_gives_way_before_the_close_x_in_one_order` (31: " 2 claude@work 63/41% " lost its x first) → green; `weekly_suffix_shows_one_window`. Snapshots regenerated once (INSTA_UPDATE=always, 6 files): 40x12 menu `1  2 claude@work 63/41% x  3`, 80x24 menu `1  2 claude@work 41%w x  3`, 40x12 usage `1  2 claude@work 95% x`, 80x24 usage `… 95% x`.
- Left: related run (running), debug build + replay3 after, whole crate, guard, rule table.
- Related `cargo test -p vr-ide ai`: `test result: ok. 449 passed; 0 failed` (+ integration binaries ok) — r1/related.out.
- F2 replay after (r1/replay3-after.out, this build): beta limited 14:50:54 → alpha (pre-limited, limit at the continue prompt, no report) → `[beta] start … --resume 11111111-…` at 14:52:30 (beta's reset 14:52 + 30 s margin) and `[beta] got line: 'Continue where you left off.'`; tab `claude@beta 5h 5% wk 18% x`. Before build: still `claude@alpha` at quit (14:42:06).
- Addendum seen in the replays: before build, after beta's reset the status bar still reads `claude@beta used 100% of its 5-hour limit (resets 14:41)`; this build: gone after the reset (r1/t-aft/03 vs t-bef/03).
- Guard: first run failed on clippy::type_complexity (limits.rs usage_recorded) → `type ShownWindow`; rerun `run-heavy.sh sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'`: `Finished dev profile … exit 0` (r1/guard.out).
- Whole crate running (r1/whole.out).
- Whole crate run 1: 2 FAILED (i18n_tests: "ai/switch.rs line 602: the key is not a string literal") → `start_wait` takes `WaitNotice` (AllLimited / NoneFree / AfterSwitch) mapped to literal keys; i18n + ai_switch tests: 91 passed. Whole crate + guard rerunning (r1/whole.out, r1/guard.out).

### Fix round 1 — final (DONE)
Files (git diff bacb498, uncommitted): crates/vr-ide/src/ai/{usage,limits,switch,tab_menu}.rs, ai/usage_tests.rs, ai_tests.rs, ai_switch_tests.rs, ui/ai_view.rs, ui/tests/ai_view_tests.rs, i18n/{en,vi}.toml (`ai_switch.wait_after_switch`, `tabs.usage_week_mark` en `w` / vi `t`), 6 snapshots ai_tab_menu{,_remove}_{40x12,80x24}, ai_usage_{40x12,80x24}.

| Finding | Fix | Proof |
|---|---|---|
| 1 major BASE-53 | `parse_window` keeps every past reset and returns `Window::at(now)` (a reset in the past, any age, reads 0 %, next reset unknown); only resets later than now+35 d are dropped; `RESET_PAST` removed. Covers reports, `read_report_at`, the helper and stored usage (`parse_usage` reads against `as_of`). | red: parse_status_rejects_bad_id_and_oversize + a_report_read_after_its_reset_reads_as_reset (late.five_hour asserted) |
| 2 major settle guard | `on_limit`: after "not switching again" → `wait_after_settle`: reads (never holds) the other accounts, waits for the earliest known reset of its own or a limited account (D90/D94 rules, `soonest_reset` / `start_wait` shared with `wait_or_notice`), notice "continuing at HH:MM on claude@x"; at the reset `wait_over` → `move_on` (switch cap respected). No reset known → the warning only, as before. | test a_limit_right_after_the_switch_waits_for_the_left_accounts_reset (red: waits_until None); replay3 before stuck on alpha, after resumes on beta by id at its reset |
| 3 minor fsync | `usage_recorded` compares the shown windows (whole percent, reset) | ai_usage_report_keeps_the_accounts_last_usage extended (red 63.4 vs 63.0) |
| 4 minor i18n | `short_usage(u, names)` with the tab's keys | ai_tab_menu_account_usage_reads_the_language_in_use (red) |
| 5 minor D97 | fixed step list; weekly-only form; active `x` dropped last for a tab with usage; tabs without usage unchanged (S1) | the_usage_gives_way_before_the_close_x_in_one_order (red at 31: lost its x first), weekly_suffix_shows_one_window, snapshots once |
| 6 notes | BASE-53 row below | — |
| QC addendum | `Warned` keeps each 90 % warning with its reset; `roll_over` removes it once the reset passed (also after a switch) | notice_once_at_90_percent extended (red with retain disabled); replay3 t-bef/03 vs t-aft/03 |

Trade-offs for the user (D97, confirm-on-return): at narrow bars the active tab keeps its `x` and its usage shrinks first, so 80x24 menu shows `2 claude@work 41%w x` (5-hour % hidden there; before `63/41%` without x), 40x12 usage `1  2 claude@work 95% x` (the inactive tab's label and usage go before the x). The weekly mark in vi is `t` (my choice; was a hard-coded `w` in both languages before A4a).
Out of scope noticed: tab menu fallback texts `limited until …` / `no usage yet` and the "hit its limit right after the switch" warning are hard-coded English (pre-existing).

Commands (real output):
- related `cargo test -p vr-ide ai`: `test result: ok. 449 passed; 0 failed` (before the WaitNotice change; i18n + ai_switch after it: 91 passed).
- whole `run-heavy.sh cargo test -p vr-ide`: `test result: ok. 1515 passed; 0 failed; 7 ignored` + integration binaries ok, `exit 0` (r1/whole.out).
- guard `run-heavy.sh sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'`: `Finished dev profile … exit 0` (r1/guard.out).
- Red-proof copies r1/switch.rs.green, r1/usage.rs.green restored with cp, `cmp` ok right after each red run.
- Nothing left running: replays end their vr-ide (ctrl+q + SIGTERM + waitpid); all background tasks completed.

## Rule compliance (fix round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE (scope = findings + addendum, red first, related set, guard as written, formatter on changed files only) | pass | table above; rustfmt on the 9 changed .rs files; guard.out |
| BASE-14/15 | pass | long runs as background tasks, no sleep loops; no pkill; user's vr-ide untouched |
| BASE-51 | pass | copies in r1/, cp back, cmp ok |
| BASE-53 stored/reported value past its reset | pass | finding 1 tests (reports a day and 400 days past read 0 %); a_record_whose_reset_passed_while_closed_reads_as_reset (stored); a_reset_window_never_shows_its_stale_percent (same run); stale 90 % notice cleared at the reset |
| COST-8/13/15 | pass | scripts only in qa-artifacts/A4a/r1; Edit/perl for edits; snapshots regenerated once after the code was final |
| COMPACT text fit | pass | the_usage_gives_way_before_the_close_x_in_one_order (12..140 cols, monotone, x kept while usage shows), bar_fits 80/40/31/25/20/16, snapshots 40x12/80x24 |
| D92 | pass | usage kept when the shown percent changes; earlier D92 tests green |
| D97 | pass | finding 5 |
| D90 / D94 / D79 / D89 | pass | settle guard now waits per D90 (time-bounded, cap kept); D94 busy rule unchanged (all_limited_but_a_busy_account_still_waits…) |
| USER-7 | pass | r1/replay3-before.out vs replay3-after.out, fake claude with claude 2.1.332 wording, FAKE_PRELIMITED mode |
| USER-2 | pass | terminal dumps r1/t-bef, r1/t-aft (tab line after the reset `claude@beta 5h 5% wk 18% x`) |
| AC-12 | pass | tab menu tests + vi account rows |
| AC-20 | pass | a_limit_right_after_the_switch… resumes `--resume <id>` on the account left; replay3 after |
| DESIGN-23 / BASE-34 | n-a | no network |

## Quick pass
### Progress
- Read the coordinator's 4 items, the D97 amendment and "A4a round 1 QC".
- QP1 (D97 amendment): `usage::one_window_suffix` (was `weekly_suffix`): the window nearer its limit by shown percent, the 5-hour one on a tie; bare ` 63%` / ` 91%w` (vi ` 91%t`); warns for the shown window, the tab's `!` for the hidden one (`any_warns`). Test `one_window_suffix_shows_the_window_nearer_its_limit` (replaces weekly_suffix_shows_one_window); D97 fit test rank now looks for ` 63% `. Snapshots regenerated once, only the 2 affected: ai_tab_menu_80x24 and ai_tab_menu_remove_80x24 now `1  2 claude@work 63% x  3   +` (was `41%w x`).
- QP2: ui/ai_view.rs line 1 back to "ui-spec".
- QP3: `a_limit_right_after_the_switch_waits_for_the_left_accounts_reset` gives personal a limit 2 h ahead after the switch (the later reset wins over the screen's "3pm"), asserts the wait for work's reset and always runs the resume-by-id half; 3 runs green.
- QP4: qp/fakebin/claude (from r1): input read byte-wise, a lone Esc closes the limit dialog and shows the input box (logged `got key: Esc (dialog closed)`); a FAKE_PRELIMITED account is limited only until the whole minute its screen shows, reports once free. qp/replay4.py running on a build of the current tree (qp/vr-ide-qp).
- QP4 replay (qp/replay4.out, build of the current tree): beta limited 15:21:31 → `[alpha] start … --resume 11111111-…` 15:21:32 → alpha's limit dialog at the continue prompt (no report) → at alpha's reset (15:22) + 30 s margin: `15:22:30 [alpha] got key: Esc (dialog closed)`, `15:22:31 [alpha] got line: 'Continue where you left off.'` (typed by vr-ide by itself), screen `⏺ alpha answers: Continue where you left off.`; user line `15:22:33 [alpha] got line: 'next step'` answered. No product defect. (The tab's `5h 100%` after the reset is the fake: once limited it keeps reporting 100 % with a fresh reset.)

### Quick pass — results
Files changed in this pass: crates/vr-ide/src/ai/usage.rs, ai/usage_tests.rs, ai_switch_tests.rs, ui/ai_view.rs, ui/tests/ai_view_tests.rs, snapshots ai_tab_menu_80x24 and ai_tab_menu_remove_80x24. Scratch: qa-artifacts/A4a/qp/ (fakebin/claude, replay4.py, replay4.out, t-qp/, related.out, guard.out, vr-ide-qp).
- Related `cargo test -p vr-ide ai`: `test result: ok. 449 passed; 0 failed; 0 ignored` + integration binaries ok, `exit 0` (qp/related.out).
- Guard `run-heavy.sh sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'`: `Finished dev profile [unoptimized + debuginfo] target(s) in 5.70s`, `exit 0` (qp/guard.out).
- Nothing left running (the replay quit its vr-ide with ctrl+q, SIGTERM and waitpid; every background task finished). No staging, no commits.

| Rule | Status | Evidence |
|---|---|---|
| BASE (scope = the 4 items, test for the change, related set, guard as written, rustfmt on changed files) | pass | above |
| BASE-54 / COST-13 | pass | scratch only in qa-artifacts/A4a/qp |
| COST-15 | pass | only the 2 affected snapshots regenerated, once |
| D97 (amended) | pass | one_window_suffix test; fit test; 80x24 `63% x` |
| USER-7 | pass | replay4: Esc, then the continue prompt typed by vr-ide (fake.log lines above) |
| AC-20 | pass | a_limit_right_after_the_switch… resume-by-id half now always runs |
