# Review A2 (code + security) — commit 7363a51 on a2-task

Tools available: Read, Bash (read-only use), Write (this file only), Skill, SendMessage, SubagentHandback.

## Files read
- crates/vr-ide/src/ai/limits.rs — read (diff + is_rule/strip/is_prompt/Screen/wraps/message/last_content/claude_limit/local_time/split_zone/report_reset/check/act)
- crates/vr-ide/src/ai/switch.rs — read (diff + tick/on_limit/room/start/watch/start_screen/is_choice)
- crates/vr-ide/src/ai/limits_tests.rs — read (diff)
- crates/vr-ide/src/ai_switch_tests.rs — read (diff)
- also followed: ai/mod.rs `session_id`/`started`; evidence qa-artifacts/A2/{fakebin/claude, menu.js, limitline.js, t-after*/02-limit-screen.txt}

## Findings

[major] crates/vr-ide/src/ai/limits.rs:428-457 (used by find_limit :500-505) — the limit line plus its dim hint row is read as one wrapped message at some panel widths, so the real limit screen is still missed
Scenario: claude puts a dim row under the limit line, indented to the same column (`/upgrade to increase your usage limit.`, or `Opening your options…` when it opens the dialog by itself, `s0.opening_options` in limitline.js). `wraps(prev, next)` joins the hint when `used + 1 + first_word > cols - 4`. Example with the test's own LIMIT_TAIL: the line `  ⎿  You've hit your 5-hour limit · resets 3pm (UTC)` is 52 cells. In a 53–64 column panel it does not wrap, but `52 + 1 + len("/upgrade") = 61 > cols - 4`, so the hint is joined. The text becomes `… resets 3pm (UTC) /upgrade to increase your usage limit.`, `split_zone` finds no closing `)`, `clock` fails, `claude_limit` → None, `find_limit` → None. Nothing switches (USER-7 fails again). The same happens when the line wraps and its last row ends within about 13 cells of the edge (the real `(Asia/Ho_Chi_Minh)` line at 67–78 columns). That is roughly 15–20 % of AI panel widths. The 47-column repro and the 80-column tests miss it by chance. agents_limit only rescues this case when other `⎿ … 429` rows are on screen and the report is at 100 %.
Fix: in `find_limit` (and `agents_limit`), when the fully joined text fails `kind.limit`, try the shorter joins (rows r..=k, k from last down to r) and take the first that matches, using that `k` as `last` for `last_content`. Add `hit_cols("claude", &claude_limit_dialog(LIMIT_TAIL, &three), 60)` == hit, plus the same at a width where the line wraps with a long last row.

[minor] crates/vr-ide/src/ai/limits.rs:332-339 — BASE-16: the `choice` closure copies `switch::is_choice` (switch.rs:848)
Scenario: the two checks for "a numbered choice row" can drift apart (one learns `❯ 10)`, the other doesn't), and dialog detection and start-screen detection then disagree.
Fix: move `is_choice` to limits.rs as `pub(super)` and call it from both places.

[minor] crates/vr-ide/src/ai/switch.rs:103-106 — the `Pending::id` doc still says `None` happens "only for a switch chosen by hand". After AC-20 the automatic switch also sets `None` (no id, or history not shared).
Fix: update the comment.

Judged, no finding:
- Dialog matching: needs a rule, then the exact title within the next two rows, then a selected numbered choice. Permission prompts and other numbered dialogs have other titles. The dialog alone counts as input, never as a hit. Colours are not in grid text. Scrolled-back screens are skipped (`scroll_offset`).
- The 12-row window: `output_window_start` now counts output rows only, so a 6-choice dialog no longer pushes the line out. Tested.
- agents_limit: needs a `⎿` row ending in a whole claude message plus `report_reset` (≥100 %, reset inside [now, now+8 d]). `s.usage` is cleared on a switch. `resumed`/`typed_has` filters still apply.
- AC-20 new conversation when there is no id: matches the AC (D65 wording). Validation and `shared` still decide the id, so no foreign id is passed and `--continue` is never used. Nothing is typed into a fresh conversation. The rewritten tests assert all of this, so the rewrites are justified.
- Continue prompt: `watch()` is unchanged. It is typed once, after the quiet idle box, and only if no user input arrived.
- Spoofing: a fake line plus dialog is the same class as SEC-26 (a bare fake line as last content already triggered before A2). The bound is one switch per event, `SETTLE`, and 3 per 30 min then auto-switch off. That is enough for an interruption-only effect. One residual risk existed before A2: a spoofed sticky line records the account as limited for up to 8 days.
- uncertain: the agents' `⎿  Error: API Error: 429 …` row format and whether claude stays quiet for 1 s while the dialog is open come from the developer's reading, not from kept evidence. The binary does format errors as `API Error: <code> <msg>`.

## Rule check A2
| Rule | Result | Evidence |
|---|---|---|
| USER-7 | fail | works at 47 cols (t-after/fake.log), misses the limit screen at widths where the hint row is joined (finding 1) |
| AC-20 | fail | same width gap; no-id → new conversation + notice correct (switch.rs:354, :658-661) |
| D79 | fail | main-session screen not robust across widths (finding 1); agents case ok |
| AC-12 | pass | manual path untouched except a comment; `p.manual` branch unchanged |
| D63 | pass | order_after untouched |
| D64 | pass | login path not in diff |
| D65 | pass | manual new-conversation notice unchanged |
| D72 | pass | Start::Id or StartMode::New only; tests assert no `--continue` |
| D81 | pass | auto-switch on limit implemented (AC-20) |
| SEC-24/SEC-31 | pass | id = validated session_id filtered by `shared`; forged ids never passed (tests) |
| SEC-26 | pass | dialog alone no hit; agents rows need the report (tests) |
| SEC-29 | pass | SWITCH_MAX/SETTLE unchanged and reached on the new path |
| SEC-30 | pass | prompt once, idle box, not into a fresh conversation |
| BASE-1 | pass | 4 files, within the brief |
| BASE-2 | pass | contract change only as AC-20 states |
| BASE-3 | pass | red test + mutation output in notes |
| BASE-9 | pass | screen text still untrusted (see SEC-26) |
| BASE-16 | fail | duplicated choice check (minor finding) |
| BASE-20 | pass | removed notice text grepped; only tests referenced it |
| BASE-23 | pass | dialog, agents, no-id, codex paths tested |
| BASE-37 | pass | before/after repro on a real --tui build (one width only) |
| BASE-45 | pass | AC-20 in 01_spec.md line 62 |

CHANGES_REQUESTED

## A2 re-check (fix round 1) — commit 8be8949

### Files read
- crates/vr-ide/src/ai/limits.rs — read (round diff)
- crates/vr-ide/src/ai/switch.rs — read (round diff)
- crates/vr-ide/src/ai/limits_tests.rs — read (new sweep and under-the-request tests, by name and assertion only)
- evidence: notes `## Fix round 1`, round1/repro-line-summary.txt

### Earlier findings
- [major] hint row joined into the limit line: fixed. `message_where` tries the longest join first, then each shorter one (limits.rs:460-484). It is used by find_limit, agents_limit and login_in, and no caller of the old `message` is left. `last_content` now starts from the shorter join's last row. The rows after it passed `wraps`, so they are indented at least to `col`, and the hint rows still pass. The 29..=200 column sweep and the mutation output confirm it.
- [minor] BASE-16: fixed. There is now one `limits::is_choice` (limits.rs:349), called from `limit_dialog` and from `switch::start_screen` (switch.rs:884).
- [minor] `Pending::id` doc: fixed (switch.rs:103-106).

### New changes, judged
- A marker row now ends the typed continuation (limits.rs:387-397). This only stops the prompt loop from adding rows to the input; it never removes input. Rows inside the live input box are marked by the rule pair before the loop, so a multi-line paste or typed text with a `⎿` line inside the box stays input. The change matters only for a request already in the transcript (`❯ …` echo). A `⎿` line there that is exactly a limit message counts only if all of these hold: it is the last content (claude's `⏺` reply at column 0 fails `last_content`), it is not in `typed_text` (`typed_has`), the run is not a resumed one, and the screen has been quiet for 1 s. claude also folds large pastes into `[Pasted text #n …]`. A user can therefore lose nothing that matters. The fix also covers the most direct USER-7 case, one request that meets the limit, which the line repro shows switching at 47/60/70 columns.
- Shorter-join false hits: a shorter join counts only when its text is a whole limit message (`kind.limit`, or for agents_limit a `⎿` row plus the 100 % report). An extra hit needs printed text whose wrap falls exactly at the end of a whole message. That is attacker-printed text, the same SEC-26 class as a bare fake line, and it stays bounded by one switch per event, SETTLE, and SWITCH_MAX (3 per 30 min, then off). It is not a new class.
- Uncertain, no finding: the evidence now says the agent row is probably `⎿  Error: You've hit…` rather than `… API Error: 429 …`. agents_limit takes any prefix before the message, and all three forms are swept.

No new findings.

## Rule check A2
| Rule | Result | Evidence |
|---|---|---|
| USER-7 | pass | found at every width and right under the request (sweep tests); repro-line-summary: `--resume <id>` + continue prompt at 47/60/70 cols, no user key |
| AC-20 | pass | main, agents-only and line screens switch; no id gives a new conversation + notice (unchanged since round 0) |
| D79 | pass | main-session screen and agents rows detected; resumes by itself |
| AC-12 | pass | manual path untouched |
| D63 / D64 / D65 | pass | not touched this round |
| D72 | pass | Start::Id or StartMode::New only |
| D81 | pass | AC-20 implemented |
| SEC-24 / SEC-31 | pass | id handling unchanged |
| SEC-26 | pass | shorter join needs a whole message; marker change cannot touch live input-box rows (see above) |
| SEC-29 / SEC-30 | pass | unchanged |
| BASE-3 | pass | red + mutation outputs (round1/red*.out, mutation*.out) |
| BASE-16 | pass | single `is_choice` |
| BASE-51 | pass | perl incident: file restored from HEAD, damaged copy kept and compared (notes) |

APPROVED

## Fix round 2 review — commit d2f2ad9

### Files read
- crates/vr-ide/src/ai/limits.rs — read (round diff + `check`, `act`, `Screen::new`, `find_limit`)
- crates/vr-ide/src/ai/switch.rs — read (round diff + `tick`, `room`, `choose`, `typed` set/reset in ai/mod.rs)
- crates/vr-ide/src/ai/limits_tests.rs — read
- crates/vr-ide/src/ai_switch_tests.rs — read (all hunks; no stray lines left from the perl incident)
- evidence: notes "## Fix round 2", round2/red*.out, mutation-d90-*.out, round2/fakebin/claude, claude-strings.txt
- Targeted run: `cargo test -p vr-ide --lib -- ai_switch limits` → 87 passed, 0 failed.

### Findings

[major] crates/vr-ide/src/ai/limits.rs:1379-1380 with :1409-1418 — a busy read uses up the pending spell, so a limit screen that stops drawing is never read again
Scenario: claude draws without a break for 2 s or more (the user types a long prompt, then the spinner runs), then shows the limit line and dialog and stops drawing. The next busy read falls due less than 1 s after that last frame, before the quiet second. This happens about half the time, depending on when that read falls. The busy read sees the limit once, stores `busy_hit`, sets `pending = false` and `continue`s. No more output comes, so `pending` stays false: no confirming busy read, no quiet read. No switch happens until something else draws. Round 1 always read this screen once the quiet second had passed, so this is a regression for a static limit screen. A static login screen (D64) is lost the same way, because busy reads ignore login. The replays miss it because the harness types at once and the fake draws in one write. A quiet read at +1 s always comes before the +2 s busy read.
Fix: in the busy branch, keep `w.pending = true` and set `w.pending_since = Some(now)`. The quiet read then still happens when the drawing stops, and the next busy read comes 2 s later. Test: continuous output for about 3 s, then one static limit frame timed so that the busy read falls inside its first second. The test expects a switch.

[major] crates/vr-ide/src/ai/switch.rs:478-483 and :509 — the D90 timer runs on `Instant` (CLOCK_MONOTONIC, which stops during suspend), so after suspend/resume the wait fires late by the time spent asleep
Scenario: the limit hits at 20:00 and the reset is 21:30. The laptop sleeps from 20:10 to 23:00. On resume `Instant` has moved only 10 min, so the session goes on at about 00:50, not right at 23:00. A wall clock moved backwards does not affect it. The brief asked for clock jumps to be handled, and they are not.
Fix: `Wait` already holds `reset` in unix seconds. In `wait_over`, fire when `usage::now_secs() >= w.reset + RESET_MARGIN` (keep `at` only as a second trigger if wanted). Add a test with a reset in the past by the wall clock but not by the loop clock.

[minor] crates/vr-ide/src/ai_switch_tests.rs (D90 tests) — the Esc branch (`limit_dialog` shown at the reset) and the cancel conditions other than typing have no unit test. The untested cancels are a manual switch (pending), auto-switch off, the run exiting or replaced (pid), and the cap on the wait-other path. Esc is covered only by the f-wait-here replay, and mutation-d90-2 tests only `typed`.
Fix: add one test per cancel and an AGENT mode that keeps the dialog until it gets Esc.

### Questions from the brief
- **Live text and redraw:** `resets 9:30pm (Asia/Ho_Chi_Minh)` is an absolute clock time (`uA(resetsAt,…)`), not a countdown. The text compared between reads is only the whole limit message, because the longest join must be a whole message. So a spinner or timer row inside or below the dialog/box cannot stop two reads from matching. Uncertain: a drawing row between the limit line and the dialog would fail `last_content` on every read, as it did before this round. The strings do not show where claude draws. The fake puts the timer below the dialog.
- **False positives:** busy reads use the same `find_limit`/`agents_limit`, `typed_has`, `resumed` and `last_content` rules. Permission prompts, code blocks, buried output and a quoted line in the user's own text stay non-hits. Unit tests and the c/d replay rows confirm this. No new class.
- **Stale fix vs a genuine limit:** a new limit line is always below the latest request (the x3-late, x2-late and fresh-limit tests pass). Uncertain: if claude shows a queued user message above the box while the limit screen is up, the request row now hides that genuine limit.
- **Exactly one timer:** yes, `Option<Wait>` per session. `on_limit` clears it first, and only `wait_or_notice` sets it.
- **Prompt into a used session:** no. `switch.typed` is reset at the event (tick:340) and set by any key, paste or mouse report. `wait_over` cancels on it, and `watch` checks it again before typing.
- **Esc:** sent only when `limit_dialog` (rule + exact title + numbered choice) is on screen at the fire time. The prompt comes later, through `watch` (quiet idle box). Uncertain: claude's own auto-resume (`Don't continue automatically` / `auto-resume` in the strings) may continue at the reset by itself. vr-ide would then type one extra continue prompt once that turn goes idle (within PROMPT_WAIT).
- **Cap:** respected. `move_on` checks `room` before `choose`, and the own-account path starts no run. Uncertain: if claude shows the reset rounded down and the real reset is more than 30 s after the shown minute, the prompt meets the limit again. The just-passed reset is then excluded (`t > secs`), and the session waits for another account or stops at the notice. Using the report's exact `resets_at` when it is later would close this.
- **Open point (mixed skips):** I recommend waiting for any known reset ahead, at least the session's own one, even when another account was skipped as Busy, NotLoggedIn or never used. Each account can be held by only one session, so a user with one tab per account never gets D90 as built. At the fire time `choose` checks again anyway. This is the user's decision.
- **BASE-51 incident:** switch.rs doc lines 1-59 are identical to HEAD~1 (the diff starts at line 60). The ai_switch_tests.rs hunks contain only the intended changes. Nothing is left over.
- **Test quality:** red outputs are real (3 stale, 1 busy, 4+1 mutation FAILED with assertion panics). The mutations were restored by cmp.

## Rule check A2
| Rule | Result | Evidence |
|---|---|---|
| USER-7 | fail | live drawing case fixed (live2/live3, unit test), but a static limit screen after continuous drawing can be missed (finding 1) |
| D79 | fail | same as finding 1 for the main-session screen |
| D90 | fail | timer, cancel on typing, notice and cap correct; suspend makes it fire late (finding 2) |
| AC-20 / AC-12 / D72 | pass | unchanged paths; `--resume <id>` only; a manual switch cancels the wait |
| SEC-26 / BASE-9 | pass | busy reads need the same message twice under the same rules |
| SEC-29 | pass | `room` before `choose` on every `move_on` |
| SEC-30 | pass | prompt once via `watch`; `typed` cancels |
| BASE-3 | pass | red*.out, mutation-d90-*.out |
| BASE-16 | pass | `move_on`, `limit_dialog`, `watch` reused |
| BASE-23 | fail | cancel paths and Esc branch untested (minor finding) |
| BASE-51 | pass | repaired; no leftovers in the diff |

CHANGES_REQUESTED

## Review round 3 — commit aba6481 (against d2f2ad9)

### Files read
- crates/vr-ide/src/ai/limits.rs — read (round diff + whole `check`, `act`, `typed_input`, `restarted`, `parse_when`/`local_time`, `record_limit`/`record_guess`)
- crates/vr-ide/src/ai/switch.rs — read (round diff + `tick`, `on_limit`, `move_on`, `wait_or_notice`, `exact`, `wait_over`, `room`, `choose`, `known_usable`, `take`, `start`, `watch`, `next_after_login`)
- crates/vr-ide/src/ai_switch_tests.rs — read (all D90/D94 tests and helpers, lines 560-1060)
- event_loop.rs `background_pass`/`poll_interval` (the wait is checked every pass, 50 ms at most when idle)
- evidence: notes "## Fix round 3" and its "## Rule compliance" table, round3/red.out, mutation-r3.out, guard.out; `cmp` worktree limits.rs/switch.rs = round3/*.fixed; round3/switch.rs.head = d2f2ad9
- claude 2.1.332 reset formatter (`JN`): `toLocaleTimeString({hour, minute: u===0?undefined:"2-digit"})` — the shown reset is the reset floored to the minute
- real reset values on this machine (state/usage files): all have seconds = 0 (minute-aligned)
- Run: `cargo test -p vr-ide --lib ai_switch` → `64 passed; 0 failed`; worktree clean (`git status --short` empty)

### Round-2 findings
1. Busy read keeps the spell — **fixed**. limits.rs:1413-1416 sets `pending`/`pending_since` in the busy branch; a still screen gets its quiet read 1 s later, a drawing screen its next busy read 2 s later (same cadence as before). `handled`/`limit_seen` still give one event per limit, so busy + quiet cannot double-switch. Test a_limit_screen_that_goes_still_after_a_busy_spell_still_switches was red on d2f2ad9; still-after-busy replay 20/20 (11/20 before).
2. Wall clock — **fixed**. switch.rs:554-556 ends the wait at `wall() >= reset + 30 s`, with `Instant` `at` as fallback. Suspend: the loop runs every ≤50 ms, so it fires at the first pass after resume (tests the_wait_for_*_follows_the_wall_clock). Clock set back: `at` still fires at the right time, and the other-account path passes `wall().max(w.reset)`, so `choose` sees the target as free. `exact` takes the report's second of the same window (±60 s); real resets are minute-aligned, so this is a safety net only. The "known to the minute + 30 s" worry for another account's reset does not hold in practice (resets have :00 seconds; claude floors to the minute, so shown = real).
3. Tests — **fixed**. The Esc, four cancel and cap tests exist, and the mutation run fails them (mutation-r3.out, 7 FAILED). Gap left: see minor 2.
4. D94 — **built**. `Skip::Busy` no longer blocks the wait (switch.rs:500). Other reasons still give the notice (an_unused_account_among_the_limited_ones_does_not_wait). Note: `Busy` is only an exclusive hold (removal/setup); a shared tab on an account is not Busy. D94's wording ("one session per account") does not match the code; the leader should correct the decision text.

### Findings

[major] switch.rs:567-594 (wait_over own path) with limits.rs:1447-1459 (act) — a continue on the session's own account that meets the limit again stops with no notice and no new wait
Scenario: the own-account wait ends while the account is still limited. This happens when the wall clock is ahead (now reachable in round 3: the developer notes that a clock set forward ends the wait early), or when another window still binds at the reset (for example, a full 7-day window behind the 5-hour one shown). `wait_over` closes the dialog and `watch` types the prompt, but `limit_seen` stays `true` from the old event. claude draws the spinner (busy reads only, and they never call `act`), then shows the limit line again. The quiet read finds the hit, and `act` returns at `if s.limit_seen { return false; }`. You get no "hit its usage limit" notice, no switch, no new wait, and the last message on screen is "its limit has reset; continuing". This is the USER-7 failure shape (stuck while away). The other-account path is not affected, because `start` clears `limit_seen` and then stops with "hit its limit right after the switch; not switching again".
Fix: when `watch` writes the continue prompt for a `here` pending, set `s.limit_seen = false` (the old line is above the new request, so `find_limit` already ignores it). A re-limit is then a new event: `on_limit` → `move_on` → a new wait for another known reset, or the "all limited" notice. That is bounded: each re-arm needs a new limit after a typed prompt, and the cap holds. Test: an own-account wait, the wall skew past the reset, AGENT answers the prompt with the limit screen → expect a notice (or a new wait), not silence.

[minor] switch.rs:514 wait_or_notice notice — with the other accounts skipped only as Busy (D94), the notice still says "all claude accounts are limited — continuing at …", which is not true for the busy one.
Fix: say "no other claude account is free — continuing at … on …" when any skip is `Busy`.

[minor] ai_switch_tests.rs — some fallbacks have no test: the wall clock set back (the `Instant` fallback, switch.rs:555 `now < w.at`) and a login screen after a busy spell (D64, the same two lines). Removing the `&& now < w.at` fallback would still pass every test.
Fix: a test with a negative `WALL_SKEW` that steps the loop clock past `at` and expects the continue.

### Hunted, nothing found
- Double switch / ping-pong: one event per `limit_seen`; at most one `Wait` per session (`on_limit` clears it); a re-armed wait only takes resets `> secs`; SWITCH_MAX is checked in `move_on` before `choose`; the resume counts as a start (cap test).
- A wait that never ends or never cancels: the wall clock and `Instant` are both triggers; cancels on typed, pending, auto-switch off, exit, pid change (tests); a closed session drops it.
- User typing: `typed` is checked in `wait_over` before the Esc, and again in `watch` before the prompt.
- Installed build: the loop wakes ≤50 ms (POLL) even with the panel hidden; the formatter and the real resets are minute-aligned, so the parsed reset + 30 s is after the real reset.

## Rule check A2 r3
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 3 files changed (limits.rs, switch.rs, ai_switch_tests.rs), all in A2's scope (`git show --stat aba6481`) |
| BASE-2 | pass | D90 and D94 behaviour as decided; `Wait`/`exact`/`count_start` internal (test-only hooks `#[cfg(test)]`); notice-wording nit filed as minor |
| BASE-3 | pass | round3/red.out `55 passed; 8 failed` on the round-2 code (findings 1, 2 and D94 tests); mutation-r3.out `4 passed; 7 failed` for the tests of existing code |
| BASE-4 | pass | notes "### Evidence (round 3)" quote the outputs; files present in round3/; my run `64 passed; 0 failed` |
| BASE-9 | pass | the screen stays untrusted: the busy read still needs the same message twice; the quiet read uses the unchanged `find_limit`/`typed_has`/`resumed` rules; no new input path |
| BASE-16 | pass | `usage::now_secs` reused through `wall()`, `move_on`/`choose`/`watch` reused; harness reused from qc3 |
| BASE-20 | pass | nothing removed (the diff only adds and changes lines) |
| BASE-50 | pass | n-a for the developer; harness kept in qa-artifacts/A2/round3/h; worktree clean apart from the commit |
| BASE-51 | pass | round3/*.head and *.pre-fix copies; worktree limits.rs/switch.rs `cmp`-identical to round3/*.fixed; switch.rs.head = d2f2ad9 |

CHANGES_REQUESTED

## Review round 4 — commit fcfad76 (against aba6481)

### Files read
- crates/vr-ide/src/ai/limits.rs — read (round diff + `check`, `act`, `find_limit_at`, `after_prompt`, `continued_with`, `typed_input`)
- crates/vr-ide/src/ai/switch.rs — read (round diff + `tick`, `on_limit`, `move_on`, `wait_or_notice`, `room`, `turn_off`, `start`, `watch`)
- crates/vr-ide/src/ai/limits_tests.rs — read (new test)
- crates/vr-ide/src/ai_switch_tests.rs — read (AGENT `again`/`relogin`, 7 new tests, 1 changed expectation)
- crates/vr-ide/src/i18n/en.toml, vi.toml — read (`[ai_switch]`)
- vr-term types.rs `row_text` (wide spacers skipped, so the mark matches wide text)
- evidence: notes "## Fix round 4 (escalation)" and the round-4 "## Rule compliance" table; round4/red.out (`65 passed; 6 failed`), mutation-r4.out (M1-M5 all FAILED, `restored: cmp clean`), relimit-before.out (2 FAIL, cont=1, silent), relimit-after.out (2 PASS, cont=2, 47 cols), guard.out (`guard exit 0`); worktree limits.rs/switch.rs `cmp`-identical to round4/*.fixed; `git status --short` empty
- Run: `cargo test -p vr-ide --lib ai_switch` → `71 passed; 0 failed`

### Round-3 findings
1. [major] silent stop after a continue on the own account — **fixed**. Why the reviewer's reset was not used: the developer's reason holds. `find_limit_at` only returns a line that is still the last content above the input box (`last_content`). When the prompt is still in the input box or queued below it, the old line stays the last content, and a plain `limit_seen = false` reads it as new. `after_prompt` covers this: a prompt row under the line means the line is old (input rows count, because `rposition` scans every row). Paths: own account limited again (clock ahead) → `none_left` notice, test 1 plus the replay "here" (second wait, cont=2). A 2 h limit while the others reset earlier → a new wait for beta, then the switch (replay "other"). 7-day window → a new wait for the other account's reset, then resume there (a_longer_window_…). All three were red or FAIL on aba6481.
2. [minor] busy-account wording — **fixed** in en. vi: see minor 1.
3. [minor] fallback tests — **added**. M1 (`&& now < w.at`) and M3 fail them.

### Checks
- (2) "Prompt nowhere means new" during normal answering. When the run is not limited, the old line stops being the last content as soon as claude puts the request row (or any output) under it. `find_limit_at` then returns None, and `act` clears `limit_seen`, `typed` and `after_prompt` (limits.rs:1500-1504). A prompt scrolling off can only happen after output was printed under the old line, so the fallback is never consulted then. At 47 columns the 16-character mark fits on the first row of the input box and of the transcript, and the replay passed at 47. A prompt that wraps after 16 characters does not matter. A real re-limit after a long answer has the prompt off screen → new, which is the intended case. Double event: `act` sets `after_prompt = None` on the new event, so the same line cannot fire twice. A second round's prompt is the lowest row with the mark (limits test, case 3).
- (3) Cap: each continue is pushed to `times`, and `room` is checked in `move_on` before any wait or switch. A chain of continue → re-limit → wait is cut off at 3 in 30 min (cap test, M4 red). The "right after the switch" stop: `continued` is cleared by `start`. continue → re-limit → switch to B → B limited within SETTLE still stops (`recent` is true again). Counting continues can stop a third real switch one step earlier inside 30 min. That is acceptable under SEC-29 (bounded automation); wording in minor 2.
- (5) Tests are load-bearing: red on aba6481 (6), mutations M1-M5 each fail at least one new or existing test, M5 fails all_limited_waits_for_the_reset_then_continues (the queued-prompt false positive).

### Findings

[minor] crates/vr-ide/src/i18n/vi.toml:774 — `wait_none_free` drops "other"
Scenario: the vi notice reads "không còn tài khoản claude nào dùng được — tiếp tục lúc 13:05 trên claude@work". It says no claude account is usable, then continues on a claude account; en says "no other … is free".
Fix: "không còn tài khoản {tool} nào khác rảnh — tiếp tục lúc {when} trên {account}". (The other notices of this module — reset, cap, "right after the switch" — are still hard-coded English. That is pre-existing; put it in a follow-up i18n pass.)

[minor] crates/vr-ide/src/ai/switch.rs:629 — the cap notice counts continues as "account switches"
Scenario: three continues at resets on claude@work (no account changed) → "claude@work: 3 account switches in 30 minutes; auto-switch is off". The text is wrong, but the behaviour is right.
Fix: when any counted entry was a continue, use "3 automatic restarts in 30 minutes" (or neutral wording for both cases). Move it to the catalog at the same time.

[minor] crates/vr-ide/src/ai/limits.rs:1291 (typed_input) — a line typed by hand that claude answers at once with a new limit is not a new event (open point in the notes)
Scenario: the user types "go on" at the limit (this cancels the wait), and claude prints a new limit line before any read has seen the old one gone. `limit_seen` stays true and `after_prompt` is None, so the new limit is not acted on. This is the pre-round behaviour. The user was at the keyboard a second earlier and sees the line, so this is not the away case USER-7 covers.
Fix (follow-up): in `typed_input`, on a sent non-empty line while `limit_seen`, set `after_prompt` from that line's first 16 characters as well.

### Hunted, nothing found
- Ping-pong between accounts after a continue: bounded by the SETTLE stop after the next real switch, and by the cap.
- A wait or notice loop when the re-limit shows the same, already passed reset (clock ahead): `wait_or_notice` takes only resets after `secs`. The result is the notice, with nothing more typed (test 1 runs a day further: 3 log lines).
- Agent rows only (`row = None`) with the prompt visible → not new. Agents need seconds, so a read with no hit clears `limit_seen` first (the existing rule).
- The tab write fails after the mark is set: the old line then counts as new, but `on_limit` returns on `!s.running()`, or at worst gives one spare notice.

## Rule check A2 r4
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 6 files (`git show --stat fcfad76`): limits.rs, switch.rs, the two test files, en/vi.toml; all auto-switch scope |
| BASE-2 | pass | D90 re-limit acted on as a new event; SEC-29 cap kept, and continues count; D94 wording in en; `new_event`/`continued_with` are crate-internal; no contract change |
| BASE-3 | pass | round4/red.out `65 passed; 6 failed` on aba6481; mutation-r4.out M1-M5 each FAILED (4/2/2/1/2) |
| BASE-4 | pass | notes "### Evidence (round 4)" match the files in round4/; my run `71 passed; 0 failed` |
| BASE-9 | pass | the screen stays untrusted: a second event still needs `find_limit_at` (last content, unchanged rules) plus the position of a prompt vr-ide typed; `typed_has` filter kept; each continue counts toward the cap |
| BASE-16 | pass | reuses `App::tf`, `room`/`times`/`turn_off`, `find_limit` (wrapped, not copied), test helpers `waiting_here`/`seed_limit`/`limit_until` |
| BASE-20 | pass | nothing removed: the old notice text moved to the catalog unchanged (`wait_all_limited`); one test expectation changed as the round-3 review asked |
| BASE-50 | pass | n-a for the developer (notes say so); harness kept in round4/h; worktree clean apart from the commit |
| BASE-51 | pass | round4/*.head copies of all 6 files; scripted edits kept (fix.pl, fix2.pl); source `cmp`-identical to round4/*.fixed |

APPROVED
