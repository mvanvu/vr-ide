# A2 Bug (USER-7): no auto account switch when an AI session hits a usage limit
Worktree: .claude/worktrees/a2 (branch a2-task from master 62e6ceb). Mode: bug, side fe.

## Progress
- 1. Read brief, common.md, implementation skill, task row, USER-7, D79, D63–D65, D72, AC-12.
- 2. Root-cause analysis from claude 2.1.332 strings (qa-artifacts/A2/claude-strings.txt, menu.js, limitline.js): on a limit claude auto-opens the /rate-limit-options dialog (top-only rule + "What do you want to do?" + numbered choices) below the limit line; limits::find_limit rejects the hit because the dialog rule is not input and sits after the line (last_content false). Before-build started; fake claude qa-artifacts/A2/fakebin/claude written.
- 3. Before repro (bin-before = master 62e6ceb debug build, --tui 120x40, fake claude): main-session limit screen + dialog -> no switch, no limit notice, tab stays claude@alpha, fake.log shows only the alpha start; agents-only screen -> same. Red tests the_limit_dialog_under_the_line_is_a_hit / the_limit_dialog_alone_proves_nothing written in limits_tests.rs.
- 4. Fix in crates/vr-ide/src/ai/limits.rs: Screen::new marks claude limit dialog (limit_dialog: rule + "What do you want to do?" + numbered choice) as input to the bottom, input-box rules looked for only above it; find_limit window counts output rows only (output_window_start); agents_limit (AC-20) = a `⎿` row ending in a claude limit message + own report at 100% with a reset. limits tests 30/30 green. Next: integration tests in ai_switch_tests.rs, after build + repro.
- 5. Integration tests in crates/vr-ide/src/ai_switch_tests.rs (test agent script: `dialog`, `agents` commands): the_limit_dialog_switches_and_continues, background_agents_at_the_limit_switch_and_continue, background_agents_rows_alone_switch_nothing. ai_switch_tests 44/44 green. Mutation red-proof (limit_dialog -> None, agents_limit -> None, from copy qa-artifacts/A2/fixed/limits.rs, restored by cp, cmp ok): 4 FAILED (2 unit + 2 integration), the 2 negative tests pass by design. Module docs updated (the "Unverified" paragraph replaced by the verified layout). rustfmt on the 3 changed files; after-build started.

## Root cause
The auto-switch machinery (switch.rs: on_limit -> hang up -> `--resume <id>` on the next account -> continue prompt) was never reached, because the limit event never fired on claude's real limit screen. `limits.rs` matched the message only as "the last thing above the input box" and its own docs said the layout was unverified. claude 2.1.332 (strings of the installed binary, qa-artifacts/A2/menu.js, limitline.js: `openRateLimitOptions`, `_autoOpenedRateLimitKeys`, `Ye({title:"What do you want to do?"})`, `borderStyle:"round",borderTop:h,borderLeft:!1,borderRight:!1,borderBottom:!1`) opens the /rate-limit-options dialog by itself at a subscription limit, drawn in place of the input box: a plain top rule, `What do you want to do?`, numbered choices (`❯ 1. Stop and wait for limit to reset`, `Wait here, then continue automatically at …`, `Upgrade your plan`, …), `Enter to confirm · Esc to cancel`. In `Screen::new` that rule was not input (the box needs two rules), so `last_content` saw a non-indented row after the limit line ("the tool went on") and `find_limit` returned None; with any other rule higher on screen the two-rule rule instead swallowed the limit line itself as "input". Either way: no limit event, no record, no notice, no switch — exactly the user's report (nothing happened; the tab stayed on the limited account). The 12-row window also counted the dialog's rows, so a dialog with many choices pushed the line out of it.
Second gap (AC-20): when only background agents meet the limit, claude shows their 429s as `⎿  Error: API Error: 429 You've hit your …` rows (not whole-line matches, by SEC-26 design) and the main session may go back to its idle input box; nothing counted that.
Note: the installed binary the user runs (~/.cargo/bin/vr-ide, built 11:04) predates A1 too (D79); vr-ide's state file on the user's machine shows the limit of the account was recorded at 16:33 (limited_until 19:10 = "resets 7:10pm") — read-only look at `<state>/ai-account-state` (no account folder opened) — so the old build saw the line at some point (e.g. after the dialog closed) but did not switch; the current master was checked on its own with the repro below.

## Fix (crates/vr-ide/src/ai/limits.rs)
- `limit_dialog(rows)`: the lowest rule followed (one blank allowed) by the title `What do you want to do?` with a numbered selected choice below → `Screen::new` marks it to the bottom as input and looks for the input-box rules only above it. The dialog alone proves nothing: the limit line must still be right above it (test the_limit_dialog_alone_proves_nothing).
- `find_limit` counts its WINDOW (12) in non-empty rows outside the input box/dialog (`output_window_start`).
- `agents_limit` (AC-20): a `⎿` row whose text ends in one of claude's limit messages, among the last 12 output rows, counts only together with the session's own validated report saying a window is at 100 % with a reset (`report_reset`); the limit lasts until that reset. Without the report, or a report < 100 %, or a full report with no such row: no event (keeps review focus 1 / no_switch_at_100_percent_without_limit_screen). codex: none (no report).
- Unchanged and reused: one event per limit, `resumed` filter (a resumed run's old limit line is not an event), SWITCH_MAX, order (named accounts only, default never a target, A1), hang-up before start (SEC-28), resume by id (D72: never --continue), continue prompt typed once when the new run's idle box shows (SEC-30).

## Does the conversation continue by itself?
Yes: the switched run is `claude --resume <id>` on the next account (same tab, CLAUDE_CONFIG_DIR of that account, shared history), and once its idle input box has been quiet for a second vr-ide types `ai_auto_switch_prompt` (default "Continue where you left off.") + Enter — the user types nothing. The interrupted request itself is not re-sent verbatim: vr-ide never saw it as a request (it may be the agent's own turn, a background-agent result, or a user line typed long ago); the conversation history (which ends with the limit error) is resumed and the continue prompt makes the model pick up the unfinished turn from it. If the conversation cannot be resumed there (no id known, history not shared), the automatic switch does not start a new conversation silently: it notices why (`session id not known; not switching accounts` / history not shared); the manual menu switch (D65) starts a new conversation with its one-line notice.
- 6. AC-20 (coordinator, 01_spec.md line 62) also asks: if the conversation cannot be resumed, a new conversation starts with a one-line notice. crates/vr-ide/src/ai/switch.rs on_limit: no early return for an unknown id / unshared history any more; the switch goes on with `id: None` -> start() runs StartMode::New (never --continue, never the bad id), the warning reads `switched from claude@work to claude@personal (…); new conversation, the old one stays on claude@work`, and watch() types nothing into a fresh conversation. Tests updated: no_session_id_notifies_only -> no_session_id_switches_to_a_new_conversation; codex_forged_thread_id_is_not_resumed now expects a switch without `resume`/the forged id. `cargo test -p vr-ide ai`: 386 passed, 1 failed = ai::limits::tests::state_two_writers_keep_both (lock contention test, ran while the after-build was compiling; rerun alone: 1 passed — not mine, load flake). Rebuild after started.
- 7. After repro on bin-after (final code: binary 16:55 > last source edit 16:52; contains "What do you want to do?" and "the old one stays on"): main-session dialog -> alpha SIGHUP 1 s after the limit screen, beta started `--resume 11111111-2222-4333-8444-555555555555`, got "Continue where you left off." with no key from the user, tab claude@beta; agents-only -> same. Whole-package test + guard started (background).
- 8. Whole package + guard green (below); scratch cleaned (bin-before, base/ and fixed/ copies, the 780k-line strings dump deleted; menu.js/limitline.js kept as evidence; bin-after kept for qc). The mutation restore `cmp` was clean at step 5; limits.rs changed after that only by the module-doc edit and rustfmt (both before the after-build).

## Summary
- Files changed: crates/vr-ide/src/ai/limits.rs, crates/vr-ide/src/ai/switch.rs, crates/vr-ide/src/ai/limits_tests.rs, crates/vr-ide/src/ai_switch_tests.rs (no file outside the brief's list besides the two test files).
- Tests added: limits_tests::{the_limit_dialog_under_the_line_is_a_hit, the_limit_dialog_alone_proves_nothing, background_agents_at_the_limit_with_a_full_report_hit}; ai_switch_tests::{the_limit_dialog_switches_and_continues, background_agents_at_the_limit_switch_and_continue, background_agents_rows_alone_switch_nothing}; changed: no_session_id_notifies_only -> no_session_id_switches_to_a_new_conversation, codex_forged_thread_id_is_not_resumed (AC-20 new-conversation path).
- Deviations: AC-7's "no id -> notice only" replaced by AC-20's "new conversation + one-line notice" (switch.rs on_limit); SEC-24/SEC-31 kept (bad id never passed, never --continue).
- Out of scope noticed: (1) the installed ~/.cargo/bin/vr-ide (11:04) predates A1 and A2 — the user keeps seeing the old behaviour until an install from the merged master (D79). (2) ai::limits::tests::state_two_writers_keep_both failed once under load during a parallel build (lock-contention test), passed alone and in the whole-package run. (3) Accepted risk, same class as SEC-26's code-block case: an agent printing the limit line followed by a fake rule + `What do you want to do?` + `❯ 1. …` as the last thing on screen counts; the quiet rule and SWITCH_MAX bound it. agents_limit needs two signals (a `⎿` row + the session's own validated report at 100 %); an account on extra usage at 100 % whose agent prints such a row would switch once per event.
- Not done / not-run: window (GUI) replay not-run — no input-injection tool (no xdotool; BASE-17), window and --tui share event_loop::run and the same limits::check/switch::tick. Real claude at a real limit not run (needs an exhausted real account; never touched) — the layout comes from the binary's UI code, the fake draws it.

### Commands (trimmed real output)
- Before repro: `python3 qa-artifacts/A2/repro.py <A2>/bin-before/vr-ide before` (+ `FAKE_MODE=agents … before-agents`), bin-before = master 62e6ceb debug build:
  `tab now: [... 1 claude@alpha 100% x ...]` · `beta answered: []` · fake.log: `[alpha] start ARGS=--settings <settings>` / `got line: 'do the task'` / `showed the limit screen` / `[alpha] SIGHUP: exit` (only at ctrl+q). No limit notice, no switch. agents-only: same.
- Red: `cargo test -p vr-ide limit_dialog` -> `the_limit_dialog_under_the_line_is_a_hit ... FAILED left: None right: Some(LimitHit { resets_at: Some(1795791600), sticky: false })`.
- Mutation red (limit_dialog -> None, agents_limit -> None): `background_agents_at_the_limit_with_a_full_report_hit FAILED, the_limit_dialog_under_the_line_is_a_hit FAILED, the_limit_dialog_switches_and_continues FAILED, background_agents_at_the_limit_switch_and_continue FAILED; 2 passed` (the two negative tests) — restored by cp, cmp clean.
- After repro (bin-after, final code): `tab now: [... 1 claude@beta ...]` · `beta answered: ['⏺ beta answers: Continue where you left off.']` · fake.log: `16:55:36 [alpha] showed the limit screen` / `16:55:37 [alpha] SIGHUP: exit` / `16:55:38 [beta] start ARGS=--settings <settings> --resume 11111111-2222-4333-8444-555555555555` / `16:55:39 [beta] got line: 'Continue where you left off.'`. agents-only: `16:56:03 showed the agents-only limit screen` / `16:56:04 [alpha] SIGHUP` / `16:56:04 [beta] start … --resume 1111…5555` / `16:56:05 [beta] got line: 'Continue where you left off.'`. Screens: qa-artifacts/A2/t-{before,before-agents,after,after-agents}/0*.txt, result.txt.
- `cargo test -p vr-ide ai_switch_tests`: `44 passed; 0 failed` ; `cargo test -p vr-ide ai::limits`: `30 passed` (before the switch change); `cargo test -p vr-ide ai`: 386 passed, 1 failed (load flake above, rerun alone: 1 passed).
- Whole package (run-heavy, qa-artifacts/A2/test-pkg.out): lib `1276 passed; 0 failed; 7 ignored` · main `0 passed` · tests/desktop_cli `3 passed` · tests/login_helper `4 passed` · tests/statusline_helper `4 passed` · doc `0 passed`. exit 0.
- Guard as written (`cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`, clippy via run-heavy; qa-artifacts/A2/guard.out): `Finished dev profile … in 1m 35s`, exit 0 (only the pre-existing manifest warnings about vr-remote).
- Format: `rustfmt --edition 2024` on the 4 changed files only.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| fake claude + --tui driver | capabilities.md, qa-artifacts/A1 | reused A1 repro.py terminal emulator/helpers; new fake (limit screen, statusLine report, FAKE_MODE) |
| switch state machine, resume by id, continue prompt | ai/switch.rs | reused unchanged (on_limit relaxed for AC-20) |
| report windows at 100 % | limits::report_reset | reused for agents_limit |
| test agent + Env helpers | ai_switch_tests.rs AGENT, Env::{open, switched, step} | extended with `dialog`/`agents` commands |
| choice-row check | switch::is_choice | not reachable from limits.rs (private, other module); a small local closure in limit_dialog |

## Rule compliance
Current table: fix round 4 (round 3's table is in round4/04_dev_A2.md.pre-table, earlier ones in round3/04_dev_A2.md.pre-table and under "### Rule compliance (round 1|2)"). Evidence paths are under qa-artifacts/A2/.

| Rule | Status | Evidence |
|---|---|---|
| USER-7 | pass | a run continued on its own account that is limited again gets a new wait or a notice: replays on the debug build, relimit here and other 2/2 PASS after, 2/2 FAIL (silent, cont=1) on the aba6481 build (round4/relimit-{after,before}.out); 3 unit tests red first (round4/red.out) |
| AC-12 | pass | manual switch path untouched; menu_switch_* and the_wait_for_a_reset_ends_at_a_manual_switch green in round4/test-pkg.out |
| AC-20 | pass | no-id and unshared paths untouched; no_session_id_switches_to_a_new_conversation green in round4/test-pkg.out |
| BASE-1 | pass | 6 files, all auto-switch code, its tests and the two i18n catalogs the brief names (`git status --short`) |
| BASE-2 | pass | no contract change; the D94 notice wording as the review asked; the continue typed at a reset counted towards the SEC-29 cap, as the brief asked to keep the cap applying |
| BASE-3 | pass | red first: round4/red.out `65 passed; 6 failed`; mutation red for tests of existing code: round4/mutation-r4.out (M1-M5 all FAILED) |
| BASE-4 | pass | trimmed outputs under "### Evidence (round 4)"; full logs in round4/ |
| BASE-5 | pass | build, whole package and clippy through run-heavy.sh (round4/related-build.sh, final.sh) |
| BASE-6 | pass | English; comments say why (switch.rs `watch`, limits.rs `after_prompt`, `act`) |
| BASE-7 | pass | no commit |
| BASE-8 | pass | no dependency added |
| BASE-9 | pass | the screen stays untrusted: a second event needs a limit line by the unchanged `find_limit` rules after a prompt vr-ide itself typed, and each such prompt counts towards the cap |
| BASE-10 | pass | related runs (`ai_switch_tests limits i18n`: 138 passed; `ai`: 431 passed), whole package once at the end |
| BASE-11 | pass | own worktree only; no checkout, stash or reset; mutations restored by cp from round4/*.fixed, `cmp` clean |
| BASE-12 | pass | scratch in round4/ and the session scratchpad a2r4/ |
| BASE-13 | pass | nothing deleted |
| BASE-14 | pass | long commands as background tasks with the turn ended; the script with a trailing `&` was denied by the guard, reported, and rewritten with `xargs -P` on the leader's decision |
| BASE-15 | pass | nothing stopped by name; each replay ends its own vr-ide child by pid (drive.py) |
| BASE-16 | pass | "### Reuse (round 4)" |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | "### Progress (round 4)", one line per step and per replay group |
| BASE-20 | pass | nothing removed |
| BASE-21 | pass | no secrets; fake ids only; the prompt mark kept in `Watch` is a setting and shows in Debug only as a bool |
| BASE-22 | pass | test names follow their neighbours in ai_switch_tests.rs and limits_tests.rs |
| BASE-23 | pass | second limit after a continue: clock ahead, longer window, cap, old line still on screen (existing test), prompt in the input box, second round, prompt off screen, agents-only rows (limits_tests) |
| BASE-24 | pass | no stage, no commit (`git status --short`: 6 modified, nothing staged) |
| BASE-25 | pass | guard as written, last: round4/guard.out `guard exit 0` |
| BASE-26 | n-a | no rewrite into another stack |
| BASE-27 | n-a | no shared stack; tests on tempdirs |
| BASE-28 | n-a | no third-party code changed |
| BASE-29 | n-a | no browser |
| BASE-30 | n-a | no shared app records |
| BASE-31 | n-a | no containers |
| BASE-32 | pass | D63-D65, D72, D79, D90, D94 kept (whole package green; D90 own and other replays PASS) |
| BASE-33 | n-a | no other system's state relied on |
| BASE-34 | pass | not-run named under "### Out of scope / open (round 4)": real claude at a real limit, a real clock jump |
| BASE-35 | pass | behaviour change only what the findings ask, plus the cap count the brief asked to hold |
| BASE-36 | pass | auto-switch scope only |
| BASE-37 | pass | the failure replayed on real builds before (2/2 silent) and after (2/2 PASS); the unit tests drive the same `check` and `tick` the app runs |
| BASE-38 | pass | rustfmt --edition 2024 on the changed .rs files; `cargo fmt --all --check` clean in the guard |
| BASE-39 | n-a | no schema |
| BASE-40 | n-a | no outward writes |
| BASE-41 | pass | throwaway HOME, state and config per replay case under the scratchpad (drive.py env); the user's state, the running vr-ide (pid 3637798) and the account folders not touched |
| BASE-42 | n-a | no test settings changed |
| BASE-43 | n-a | no access rule |
| BASE-44 | pass | fake claude (`relimit` mode) and the test AGENT (`again` flag, `relogin`) drive every changed flow |
| BASE-45 | n-a | no spec text changed by this task |
| BASE-46 | pass | replays on the final runtime code: round4/bin/vr-ide 13:02:01 newer than limits.rs and switch.rs 13:00:29 (the restore after the mutation run, `cmp`-identical to round4/*.fixed) and the i18n files 12:54 |
| BASE-47 | n-a | no computed value shown changed |
| BASE-48 | pass | states quoted from round4/*-{after,before}.out (check.py over fake.log and result.txt) |
| BASE-49 | pass | claude never run |
| BASE-50 | n-a | developer role |
| BASE-51 | pass | every changed file copied to round4/*.head before the first edit; scripted edits kept (fix.pl, fix2.pl + fix2-*.txt, mutate.pl); mutations started from and restored to round4/*.fixed |
| COST-1 | pass | heavy commands via run-heavy.sh |
| COST-2 | n-a | developer tests only |
| COST-3 | pass | no sleep or pgrep loops (the driver waits on its PTY with select) |
| COST-4 | pass | one whole-package run at the end |
| COST-5 | pass | every replay's vr-ide and fake claude ended (`ps` check empty) |
| COST-6 | n-a | no web screens |
| COST-7 | n-a | terminal replay, no browser |
| COST-8 | pass | Edit tool and exact-string perl scripts kept in round4/; no python heredoc edits |
| COST-9 | pass | nothing left running (background tasks bbsfdlxvo, bqi092lh9, bj4k32qzt, bboinh4t5, b1ihux6an, b0wbd1mip, bzse5lj4v all completed) |
| COST-10 | pass | related set by the `ai` filter plus `i18n` for the catalog entries |
| COST-11 | n-a | no e2e target |
| COST-12 | n-a | leader rule |
| COST-13 | pass | scripts in round4/ and the scratchpad a2r4/h (copied to round4/h); nothing in TEAM_TOOLS or /tmp proper |
| COST-14 | n-a | no CI wait |
| COST-15 | n-a | no goldens |
| COST-16 | pass | full outputs in files, trimmed in the notes and in context |
| COST-17 | n-a | no images |
| COST-18 | n-a | no workspace full run |
| COST-19 | n-a | qc rule |
| COST-20 | n-a | qc rule |
| COST-21 | n-a | qc rule |
| COST-22 | pass | worktree target/ and round4/bin kept for QC |
| COST-23 | pass | replays 13:02:09-13:06:51, under 5 minutes, 6 runs in 3 groups, one progress line per group (round4/replay.out) |

## Fix round 1
Brief: review_A2.md findings (1 major, 2 minor) + confirm the failed-agent row and dialog text from the installed claude's strings. Worktree merged with master first (D60: `git merge master` -> 6ea6dc8).

### Progress
- 1. Read common.md, review_A2.md, notes; merged master into a2-task (6ea6dc8, no conflicts).
- 2. Red: new sweep tests in limits_tests.rs (the_limit_line_is_found_at_every_panel_width, background_agents_rows_are_found_at_every_panel_width; 29..=200 cols, wrap at cols-4..=cols) on the unchanged limits.rs: `the_limit_line_is_found_at_every_panel_width ... FAILED` `3288 misses, first: "29 cols (wrap 25), dialog, hint ["/upgrade to increase your usage limit."]: ... -> None"`; agents sweep ok (agent rows have no same-column row under them). qa-artifacts/A2/round1/red-excerpt.txt.
- 3. Fix: limits.rs `Screen::message` -> `message_where(r, accept)` (longest join first, then each shorter one down to the first row; used by find_limit, agents_limit, login_in); `is_choice` moved from switch.rs into limits.rs as pub(super), used by limit_dialog and switch::start_screen; Pending::id comment (AC-20). `cargo test -p vr-ide ai::` 156 passed.
- 4. Strings of the installed claude (2.1.332) read: all dim rows under the limit line (`s0` map, 8 texts) added to the sweep; the subscriber 429 error content is the limit message itself (no `API Error:` prefix), a failed tool result is `Error: <message>` -> agents sweep covers "", "Error: ", "Error: API Error: 429 " forms. Mutation (only the longest join): 2 FAILED (sweep 11670 misses + the 60-col assertion), restored by cp, cmp ok (round1/mutation.out).
- 5. Evidence saved: qa-artifacts/A2/claude-strings.txt (dialog title exact, no titleEnd on the rate-limit dialog; 8 dim hint rows; subscriber 429 text = the limit message itself; tool error = `Error: <message>`). Detection unchanged by it (title match exact; agents_limit finds the message after any prefix). Build + whole package + guard started in background (round1/heavy.sh).
- 6. Whole package + guard green (round1/test-pkg.out, guard.out). Panel percent probed with the fake's own cols log (round1 copies of repro.py/fakebin with AI_PCT -> cfg/settings.toml `ai_width_percent`): 51 % -> 60 cols, 59 % -> 70 cols. Before/after repro started (round1/repros.sh; before = qa-artifacts/A2/bin-after = 7363a51 code).
- 7. Repro at 47/60/70 cols (round1/repro-summary.txt): before and after both switch in `main` and `agents` modes — the before build at 60/70 is rescued by agents_limit (the fake's screen has 429 agent rows + a 100 % report; SIGHUP 2-3 s after the screen vs 1 s after). Added FAKE_MODE=line to the round1 fake copy (only the request + limit line + hint + dialog): NO switch at any width, before AND after (round1/repro-line-summary.txt). Cause: the user's request row `❯ do the task` right above the line is a prompt row and Screen::new took the indented `  ⎿  You've hit…` row under it as typed continuation (input) -> the line was never seen. Same bug class (USER-7), found by the brief's repro.
- 8. Red: limits_tests the_limit_line_right_under_the_request_is_a_hit FAILED (`left: None`), sweep extended with the row above (agent row / `❯` / `>` request): 206400 misses. Fix: limits.rs Screen::new — a row starting with a tool marker (`⎿`, `■`) ends a prompt's continuation. limits 33/33 green. Mutation (condition -> true): both FAILED (68796 misses), restored by cp, cmp ok (round1/mutation2.out). Sweep cost trimmed by rotating the row above over widths (each still meets every width and hint).
- Incident (BASE-51 / COST-8): a `perl -pi` with `|` both as delimiter and in the pattern rewrote one token per line of limits_tests.rs. Copy kept (round1/limits_tests.rs.damaged); file restored from HEAD with `git show` and this round's edits re-applied with the Edit tool; a diff against the damaged copy shows no clean line lost (only formatting of the new test).
- 9. Final (round1/final.sh): build, whole package, guard green; after repros on the final binary (round1/bin/vr-ide 17:36:56, newer than the last source change 17:36:31 = the cp restore; `cmp` with round1/limits.rs.fixed ok). Nothing left running (ps check empty).

### Root cause (round 1)
1. (review, major) `Screen::wraps` guesses wraps from the width only. claude draws a dim row (`s0` map: `/upgrade …`, `Opening your options…`, …) under the limit line at the same column. Whenever the hint's first word would not have fitted on the row above, the hint was joined onto the message. `claude_limit` then failed, so no hit. Fix: `Screen::message_where` tries the longest join first, then each shorter one down to the first row (find_limit, agents_limit, login_in).
2. (found by the brief's repro, not in the review) When the request the user typed is itself the one that meets the limit, the line sits right under the request row `❯ do the task` in the transcript. `Screen::new` read the indented `  ⎿  …` row as that prompt's typed continuation (input), so the limit line was never looked at, at any width. This is the most direct USER-7 case (one request, no agents). Fix: a row starting with a tool marker (`⎿`, `■`) ends a prompt's continuation.

### Changes (round 1)
- crates/vr-ide/src/ai/limits.rs: `message` -> `message_where`. The prompt continuation stops at marker rows. `is_choice` moved here (pub(super)) from switch.rs and used by `limit_dialog`. The module doc line on wrapped rows is updated.
- crates/vr-ide/src/ai/switch.rs: uses `limits::is_choice` (copy removed). `Pending::id` doc: None also on the automatic switch (AC-20).
- crates/vr-ide/src/ai/limits_tests.rs: the_limit_line_is_found_at_every_panel_width (6 messages: 5-hour / weekly / Opus × UTC / Asia/Ho_Chi_Minh; 29..=200 cols, wrapped at cols-4..=cols; 10 hint sets = none, each of the 8 `s0` rows, two rows; dialog and input box; row above = agent row / `❯` / `>` request, rotated). the_limit_line_right_under_the_request_is_a_hit. background_agents_rows_are_found_at_every_panel_width (3 error forms). 60-col assertion in the_limit_dialog_under_the_line_is_a_hit.
- crates/vr-ide/src/ai_switch_tests.rs: not changed (the switch path itself did not change; the detection is covered by unit sweeps and the real --tui repro).

### Evidence (round 1)
- Red 1: `the_limit_line_is_found_at_every_panel_width ... FAILED` `3288 misses` (first: `29 cols (wrap 25), dialog, hint ["/upgrade to increase your usage limit."] … -> None`), round1/red-excerpt.txt.
- Red 2: `the_limit_line_right_under_the_request_is_a_hit ... FAILED left: None`; sweep `206400 misses` (first: `above "❯ do the task"`), round1/red2.out.
- Mutations (each copied first, then restored with cp and checked with cmp): longest join only -> 2 FAILED, 11670 misses (round1/mutation.out). Prompt-continuation condition -> true -> 2 FAILED, 68796 misses (round1/mutation2.out).
- `cargo test -p vr-ide limits::` 33 passed (round1/green2.out).
- Whole package via run-heavy (round1/test-pkg.out): lib `1288 passed; 0 failed; 7 ignored` · main 0 · desktop_cli 3 · login_helper 4 · statusline_helper 4 · doc 0; exit 0.
- Guard as written (round1/guard.out): `cargo fmt --all --check` ok, then clippy `Finished dev profile … 20.15s`, guard exit 0 (only the existing vr-remote manifest warnings).
- Repro --tui (round1 copies of repro.py/fakebin; AI_PCT 51 % = 60 cols, 59 % = 70 cols, default = 47 cols; fake logs its cols). Before = qa-artifacts/A2/bin-after (7363a51), after = round1/bin/vr-ide:

| mode / panel | before | after |
|---|---|---|
| main (3 agent 429 rows + line + hint + dialog) 47 | switch, --resume, continue typed | same |
| main 60 / 70 | switch, but 2–3 s after the screen (agents_limit rescue, the line itself missed at 70) | switch 1 s after, --resume, `got line: 'Continue where you left off.'` |
| agents-only 47 / 60 / 70 | switch | switch |
| line (request + line + hint + dialog, no agents) 47 / 60 / 70 | **no switch** (alpha only, SIGHUP at ctrl+q) | switch 1–2 s after, `[beta] start … --resume 1111…5555`, `got line: 'Continue where you left off.'` |

  round1/repro-summary.txt, round1/repro-line-summary.txt, screens in round1/t-*/0*.txt.
- claude strings: qa-artifacts/A2/claude-strings.txt. The dialog title is exact (no titleEnd on the rate-limit dialog). All 8 dim rows are listed. A subscriber's 429 text is the limit message itself, and a failed tool shows `Error: <message>`. The earlier notes' `⎿  Error: API Error: 429 You've hit…` form is therefore probably not the real one; the real one is most likely `⎿  Error: You've hit…`. Detection already accepts any prefix and the sweep covers all three forms.

### Out of scope / open
- While the limit dialog shows a loading state (`Resetting your 5-hour limit…`, `Sending request to your admin…`: same title, no numbered choice), `limit_dialog` does not match, so the dialog rule is not treated as input. That state is short and starts only after the user picks a choice.
- Accepted risk (SEC-26 class): with the shorter joins, an agent's longer fake line that wraps exactly where a whole limit message ends now counts, the same as a bare fake line already did. SWITCH_MAX and SETTLE bound it.
- The exact Agent-tool rendering of a subagent's API error was not traced in the minified code (see claude-strings.txt).

### Reuse (round 1)
| Needed | Looked in | Result |
|---|---|---|
| choice-row check | switch::is_choice | moved to limits::is_choice, one copy (BASE-16) |
| repro driver + fake | qa-artifacts/A2/repro.py, fakebin/claude | copied to round1, added AI_PCT, cols log, FAKE_MODE=line (QC's qc/ folder untouched) |
| width sweep pattern | spawn tests `*_at_every_width` | same idea, own helpers wrap_rows/narrowest_panel |

### Rule compliance (round 1)
| Rule | Status | Evidence |
|---|---|---|
| USER-7 | pass | the limit is found at every width 29..=200 and right under the user's request; real --tui repro switches by itself and continues (`--resume <id>` + continue prompt, no user key) at 47/60/70 in main, agents and line modes |
| AC-20 | pass | 5-hour/weekly/Opus, short/long zone, every hint row, every width (sweep); agents rows in 3 forms; no-id path unchanged from round 0 |
| AC-12 | pass | manual menu switch untouched; menu_switch_* green in whole package |
| D63 | pass | order_after untouched |
| D64 | n-a | login/add-account path untouched (login_in only gets the same join fallback) |
| D65 | pass | manual new-conversation notice unchanged; Pending::id doc updated |
| D72 | pass | repro `--resume 1111…`, never --continue |
| D79 | pass | main-session limit screen found at every width and under the request; agents case kept |
| D81 | pass | automatic switch on limit, proven on the real build at 3 widths |
| BASE-1 | pass | 3 files from the brief's list (ai_switch_tests.rs not needed) |
| BASE-2 | pass | no contract change |
| BASE-3 | pass | red first for both causes + mutation red |
| BASE-4 | pass | trimmed outputs above, full in round1/*.out |
| BASE-5 | pass | build, tests, clippy through run-heavy.sh |
| BASE-6 | pass | English, comments say why |
| BASE-7 | pass | no commit (the D60 merge commit of master into a2-task came from `git merge` as the brief asks) |
| BASE-8 | pass | no dependency |
| BASE-9 | pass | screen text stays untrusted: dialog alone no hit, agents rows need the report, the shorter join still needs a whole message |
| BASE-10 | pass | related limits:: / ai:: runs while iterating; whole package once at the end, as the brief asks |
| BASE-11 | pass | own worktree only |
| BASE-12 | pass | scratch in qa-artifacts/A2/round1 |
| BASE-13 | pass | deleted only my strings dump and my own probe dirs |
| BASE-14 | pass | heavy runs and repros in background, turn ended, no polling |
| BASE-15 | pass | repro children ended by the driver; ps check empty |
| BASE-16 | pass | is_choice single copy; Reuse table |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | progress line per step |
| BASE-20 | pass | removed switch::is_choice: grep shows the only caller moved to limits::is_choice |
| BASE-21 | pass | no secrets; fake ids |
| BASE-22 | pass | test names follow neighbours |
| BASE-23 | pass | main-line, request-line, agents, dialog/box, every hint |
| BASE-24 | pass | no staging/commit by me (merge per D60 only) |
| BASE-25 | pass | guard as written, exit 0 |
| BASE-26 | n-a | no stack rewrite |
| BASE-27 | n-a | no shared stack |
| BASE-28 | n-a | no third-party code |
| BASE-29 | n-a | no browser |
| BASE-30 | n-a | no shared records |
| BASE-31 | n-a | no containers |
| BASE-32 | pass | D63–D65, D72, D79, D81 kept |
| BASE-33 | n-a | none |
| BASE-34 | pass | not-run named: real claude at a real limit (needs an exhausted account); Agent-tool error rendering not traced |
| BASE-35 | pass | USER-7 behaviour only |
| BASE-36 | pass | within auto-switch scope |
| BASE-37 | pass | before/after on a real --tui build at 47/60/70 incl. a mode where before fails |
| BASE-38 | pass | rustfmt on the 3 changed files only |
| BASE-39 | n-a | no schema |
| BASE-40 | n-a | no outward writes |
| BASE-41 | pass | only the claude executable's strings read; throwaway HOME/state in repro and tests; no ~/.claude or account folder opened |
| BASE-42 | n-a | no test settings changed |
| BASE-43 | n-a | no access rule |
| BASE-44 | pass | fake claude drives the changed flows |
| BASE-45 | pass | AC-20 in 01_spec.md |
| BASE-46 | pass | after repro on the final binary (newer than the last source change, cmp ok) |
| BASE-47 | n-a | no shown value changed |
| BASE-48 | pass | states quoted from fake.log/result.txt |
| BASE-49 | pass | claude never run, no --help probing |
| BASE-50 | n-a | developer role |
| BASE-51 | pass | both mutations from copies, restored with cp, cmp ok; the damaged test file was copied before repair (incident above) |
| COST-1 | pass | heavy via run-heavy.sh |
| COST-2 | pass | developer tests only |
| COST-3 | pass | no sleep/pgrep loops |
| COST-4 | pass | one whole-package run at the end (plus one before the 2nd cause was found) |
| COST-5 | pass | repro processes ended |
| COST-6 | pass | AI tab only |
| COST-7 | pass | terminal, no browser |
| COST-8 | pass | Edit tool for code; perl for one-line regexes. One perl with a bad delimiter damaged limits_tests.rs; it was restored (incident above) |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set limits::/ai:: |
| COST-11 | n-a | no e2e |
| COST-12 | n-a | leader rule |
| COST-13 | pass | scripts in qa-artifacts/A2/round1 |
| COST-14 | n-a | no CI |
| COST-15 | n-a | no goldens |
| COST-16 | pass | full outputs in files |
| COST-17 | n-a | no images |
| COST-18 | n-a | no workspace full run |
| COST-19 | n-a | qc rule |
| COST-20 | n-a | qc rule |
| COST-21 | n-a | qc rule |
| COST-22 | pass | target/ kept until merged |

Counts: 59 pass, 23 n-a, 0 fail (82 rule IDs, each once).

## Fix round 2
Brief: QC_FAIL on 8be8949 (05_qc_report.md "QC A2 (fix round 1)"): the resumed run redraws the old limit line; after the continue prompt vr-ide reads it as a new limit and switches again. Fresh developer, continued from these notes. Worktree a2-task at 046e46a (master merged by the leader).

### Progress
- 1. Read notes, QC section, qc2 harness (drive.py, run_all.sh, fakebin/claude), limits.rs/switch.rs. Copied the harness to qa-artifacts/A2/round2/. Before-build (046e46a) started.
- 2. Root cause found (below). Red tests written: limits_tests::a_limit_line_above_a_later_request_is_no_hit, ai_switch_tests::{the_old_limit_line_redrawn_after_the_switch_is_no_new_limit, a_later_limit_of_the_new_account_still_switches} (test AGENT gets a `stale` mode that draws like claude: full redraw, transcript above the box, resumed tail with the old limit line). Red: 3 FAILED (round2/red.out; `left: Some(LimitHit…) right: None`; `left: Some("third") right: Some("personal")`). Incident: a `perl -0pi` with `|` as delimiter left two stray lines in ai_switch_tests.rs (no copy taken first, BASE-51 miss); removed with the Edit tool, `git diff` shows only the intended hunk.
- 3. Fix in limits.rs (Screen::boxed + last_content). `cargo test -p vr-ide ai`: 394 passed, 0 failed. Coordinator added D90 (all limited: wait for the earliest reset, then continue) to this round; before replay (bin-before = 046e46a) started.
- 4. The first before replay was stopped (TaskStop) after 9 cases: I had edited the round2 fake and run_all.sh while it ran (bash reads a script as it goes), so its results are void; restarted below with the final harness.
- 5. D90 built in switch.rs (wait_or_notice, wait_over, move_on, Wait, Pending::here); limits::limit_dialog made pub(super). Tests: ai_switch_tests::{all_limited_waits_for_the_reset_then_continues, all_limited_waits_for_the_earliest_reset, the_wait_for_a_reset_ends_when_the_user_types, all_limited_without_a_known_reset_does_not_wait}; all_limited_names_the_other_accounts_reset -> all_limited_names_the_earliest_reset (D90 replaces the stop-at-notice text). Incident 2 (same class, BASE-51/COST-8): a `perl -0pi` with `|` delimiter corrupted doc line 8 of switch.rs (copy kept: round2/switch.rs.damaged); line 8 restored from HEAD, `git diff` read in full afterwards: only the intended hunks. `cargo test -p vr-ide ai`: 398 passed, 0 failed.
- 6. D90 red by mutation (copies round2/switch.rs.fixed, restored by cp, cmp clean): `filter(|_| false)` -> 4 FAILED (round2/mutation-d90-1.out; the no-reset test passes by design); cancel condition without `s.switch.typed` -> the_wait_for_a_reset_ends_when_the_user_types FAILED (mutation-d90-2.out).
- 7. After build (round2/bin/vr-ide 18:51:43, newer than the last source edit 18:49:41). Replays before (bin-before, 046e46a) and after started in parallel (round2/run_all.sh; fake gets `late` mode, RESET_IN/SEED_IN, non-canonical input with Esc closing the dialog).
- 8. (11-29) The first full after replay (pre-busy build) finished: round2/replay-after-pre-busy.out. Before replay: round2/replay-before.out, summary-before.txt (reproduces QC's defect: STALE=1 with 3 accounts gives alpha > beta(r) > gamma(r), cont=2).
- 9. Live case from the leader (installed 8be8949 build, 11-28 ~20:20): looked at vr-ide's own state only, read-only. ai-account-state: claude/mvanvu limited_until 21:30, file mtime 20:20:03. The tab's current claude (pid 241597) started 20:20:03 with `--resume <id>` and CLAUDE_CONFIG_DIR=accounts/vufixecom. Usage file stem -3- created 20:20:03. The blobs in ai/3637798-1-*/ are the change tracker's file snapshots, not terminal scrollback, so the live screen itself is not recorded. Inference: the limit was recorded in the same second the user's manual switch started the new run. The screen was read only once the hang-up stopped claude's drawing; on_limit then saw a switch pending and did nothing. A screen that keeps drawing (a spinner or running timer under the limit dialog) is never quiet for QUIET = 1 s, so before this round it was never read.
- 10. Red: ai_switch_tests::a_limit_screen_that_keeps_drawing_still_switches (AGENT `busy`: the exact live line + hint + dialog, then a row redrawn every 0.1 s) on limits.rs without the busy read: `FAILED … no switch; notices []` (round2/red-busy.out). Fix: limits.rs check() reads a still-drawing screen every BUSY_READ (2 s); a limit counts only when two such reads in a row find the same message. Green: 1 passed. Restored by cp + cmp (limits.rs.fixed).
- 11. Fake `live` mode (exact live line, then redraws every 0.3 s). Build round2/bin/vr-ide 11-29 10:17:01 is newer than every source edit. Started live.sh on bin-before (red) and the full run_all.sh on the new build (live2/live3 rows included).
- 12. Live-before replay (round2/live-before.out, summary via `python3 -I round2/summarize.py before | grep live`): at all 4 widths, STALE 1/0, 2 and 3 accounts, the old build (bin-before = 046e46a, the same content as the installed 6d9a1e7 + 8be8949) gave no limit notice and no switch for the whole 16 s the drawing limit screen was up. The read and the switch came only after the harness's teardown Esc closed the dialog and the drawing stopped (fake.log: `Esc: dialog closed` 10:17:37, then `[beta] start … --resume` 10:17:38). This is the live symptom: the limit is recorded only once the drawing stops through the user's own action.

### State at handover point (context check, 11-29)
- Done in code: (1) stale-line fix (limits.rs Screen::boxed + last_content); (2) D90 wait-for-reset (switch.rs); (3) busy read for a screen that keeps drawing (limits.rs check, BUSY_READ). Tests red→green for all three (red.out, mutation-d90-*.out, red-busy.out). `cargo test -p vr-ide ai` was green before (3); after (3) only keeps_drawing has run so far.
- Running: full after replay on round2/bin/vr-ide (10:17 build with all 3 fixes) -> round2/replay-after.out; summarize with `python3 -I round2/summarize.py after`.
- Left: related `cargo test -p vr-ide ai`; summarize after vs before into the table; whole package via run-heavy; guard as written; Rule compliance table; DONE.
- 13. `cargo test -p vr-ide ai` with all three fixes: `399 passed; 0 failed` (run during the replay, under load).
- 14. After replay done (round2/replay-after.out, summary-after.txt). Two cases had a harness picker miss (`no 'alpha' on screen`, the fake never got a line): after s1-x3-late-60 and before s1-x2-late-70. Each was rerun once with round2/rerun.sh; results are in the table. Whole package + guard started (round2/final.sh).

### Root causes (round 2)
1. **Stale limit line after a switch (QC_FAIL).** `--resume` redraws the old `⎿ You've hit your 5-hour limit …` row. After the continue prompt the transcript reads: old line, `❯ Continue where you left off.`, answer, input box. `Screen::new` marks every prompt row as input, so the request row in the transcript counted as input too, and `last_content` stopped there ("nothing after the line"). The old line therefore passed as the last thing on screen and became a new limit on the healthy account. Fix: `Screen::boxed` holds the top of the ruled input box (or the limit dialog). Above it, a prompt row is a request sent after the line: `last_content` is false.
2. **Live no-switch (installed 8be8949, 11-28 20:20).** Detection read the screen only after QUIET = 1 s with no output. claude at its limit keeps drawing (the replay models it with a running timer under the dialog), so the screen was never read. Live, the read happened only once the user's own switch hung the run up and the drawing stopped. That is why the limit was recorded at 20:20:03, the same second the user's switch started the vufixecom run with `--resume`, and why on_limit did nothing: a switch was already pending. Fix: `check()` also reads a still-drawing screen every BUSY_READ = 2 s. A limit found that way counts only when the read before it found the same message; nothing else (login, ending an event) is acted on in such a read.
3. **D90 (scope addition).** All accounts limited: wait for the earliest known reset, then continue.

### Changes (round 2)
- crates/vr-ide/src/ai/limits.rs: `Screen::boxed`, `last_content`; `check()` busy read (`BUSY_READ`, `Watch::pending_since`, `Watch::busy_hit`); `limit_dialog` made pub(super); module and `check` docs.
- crates/vr-ide/src/ai/switch.rs: `on_limit` split into `on_limit` (checks) + `move_on(app, i, now, secs)`. `wait_or_notice`: when every other account was passed over for its limit and a reset ahead is known (the session's own one included; guessed resets never), arm `Wait { at: reset + RESET_MARGIN on the loop clock, to, pid, reset }` and notice `all claude accounts are limited — continuing at HH:MM on <account>`; else the old notice. `wait_over` (from `tick`): cancelled by any input (`switch.typed`), a switch under way, auto-switch off, the run gone or replaced. When due on the session's own account, Esc closes claude's limit dialog if shown, then the continue prompt is typed through the normal `watch` (`Pending::here`). When due on another account, `move_on` with `secs = max(now, reset)` resumes by id and types the prompt once. `choose` takes `now` (secs). A new limit event replaces the wait. The cap applies: `move_on` checks `room`, and auto-switch off ends the wait.
- crates/vr-ide/src/ai/limits_tests.rs: a_limit_line_above_a_later_request_is_no_hit (5 tails × 47/60/70/100 + fresh-limit positives).
- crates/vr-ide/src/ai_switch_tests.rs: AGENT `stale`, `busy`, `bare` modes; tests the_old_limit_line_redrawn_after_the_switch_is_no_new_limit, a_later_limit_of_the_new_account_still_switches, a_limit_screen_that_keeps_drawing_still_switches, all_limited_waits_for_the_reset_then_continues (panel hidden during the wait), all_limited_waits_for_the_earliest_reset, the_wait_for_a_reset_ends_when_the_user_types, all_limited_without_a_known_reset_does_not_wait; all_limited_names_the_other_accounts_reset -> all_limited_names_the_earliest_reset (D90 text).

### New states (round 2)
| State | quit / close | input | error halfway | second event | never returns |
|---|---|---|---|---|---|
| `Wait` (D90) | in memory on the session: closing the tab or quitting drops it; an app restart forgets it (no timer after a restart) | any key, paste or mouse report cancels it (test the_wait_for_a_reset_ends_when_the_user_types) | target start fails: the normal switch error notice; own account: Esc/prompt write error shows as the run's exit, then `watch` drops it | a new limit event replaces it (`on_limit` clears it); a manual switch (pending) cancels it | the run exiting or being replaced cancels it (pid check); if the box never shows after the reset, `watch` gives "is waiting: type to continue" after PROMPT_WAIT |
| busy read (`pending_since`, `busy_hit`) | per run (`Watch::restarted` resets) | typed echo still filtered (`typed_has`) | n-a | one event per limit (`limit_seen`) as before | a screen that never settles is read every 2 s; reading costs one parse of the visible rows |

### Evidence level for real claude
- The redraw of the old limit line on `--resume` was **not** seen on real claude; it is proven on the fake only (STALE=1). From the installed binary's strings (read only, never run): the limit message is an `assistant` message with `isApiErrorMessage:!0` in the message list, and the stored-message mapping restores `isApiErrorMessage` (`...wro(n)&&{isApiErrorMessage:!0}`). The filters that drop such messages are for API requests and summaries, not for the transcript view. A redraw on resume is therefore likely but not proven. A real resume was not tried: a throwaway config dir has no login, so claude would show its login screen and not the transcript; the user's account dirs are off limits (BASE-41). The fix is correct either way (STALE=0 rows).
- The continuous drawing at the limit is inferred from the live timestamps, not observed: there is no terminal scrollback on disk (the ai/3637798-1-* blobs are the change tracker's file snapshots). The `live` fake reproduces the exact symptom on the old build.

### Replay table (round 2, --tui real builds, fake claude with real strings; before = round2/bin-before 046e46a = installed content 6d9a1e7 + 8be8949; after = round2/bin 10:17 build)
Widths 47/60/70/100 (fake-measured cols 47/60/70/99). `(r)` = `--resume <id>`; cont = continue prompts the fake got (all typed by vr-ide, no key from the user). 3 accounts = alpha, beta, gamma; 2 = alpha, beta.

| case | STALE | before (all widths) | after (all widths) | expected | ok |
|---|---|---|---|---|---|
| a-request (3 acc) | 1 | alpha > beta(r) > gamma(r), cont=2, beta wrongly limited | alpha > beta(r), cont=1, "switched from claude@alpha to claude@beta" | one switch | yes |
| a-request | 0 | alpha > beta(r), cont=1 | same | one switch | yes |
| a-hint-opening | 1 / 0 | double switch / single | single (both) | one switch | yes |
| a-main (agent rows + line + dialog) | 1 / 0 | double / single | single (both) | one switch | yes |
| b-agents (agents only, report 100 %) | 1 / 0 | double / single | single (both) | one switch | yes |
| c-perm (permission prompt) | 1 / 0 | no switch | no switch | none | yes |
| d-codeblock, d-buried | 1 / 0 | no switch | no switch | none | yes |
| e-nosid | 1 / 0 | alpha > beta (no --resume), cont=0 | same; notice "…; new conversation, the old one stays on claude@alpha" (seen at 100; clipped by the harness at 47) | new conversation | yes |
| f-alllimited (beta, gamma seeded +2 h) | 1 / 0 | notice "all claude accounts are limited until HH:MM", stops | notice "all claude accounts are limited — continuing at HH:MM on claude@alpha" (s1-47: "on claude@beta", the earlier of two resets a minute apart), wait armed | D90 notice + timer | yes |
| f-wait-here (alpha resets in 150 s, others +1 h) | 1 / 0 @47,100 | notice only, nothing later | "continuing at … on claude@alpha", then at the reset: "claude@alpha: its limit has reset; continuing", fake: `Esc: dialog closed`, `got line: 'Continue where you left off.'`, answered; same pid, no new run | continue on own account | yes |
| f-wait-other (beta, gamma reset in 100 s; alpha +1 h) | 1 / 0 @47,100 | notice only | "continuing at … on claude@beta", then alpha > beta(r), cont=1 | resume on beta at its reset | yes |
| g-cap (a1..a5 all limited on use) | 1 / 0 @47,100 | a1 > a2 > a3 > a4, then cap notice | same; "claude@a4: 3 account switches in 30 minutes; auto-switch is off…" (a5 never started) | cap | yes |
| x2-request (2 acc) | 1 | alpha > beta(r), cont=1 (QC: healthy beta then marked limited + "all limited") | alpha > beta(r), cont=1, no "all limited" | one switch | yes |
| x2-request | 0 | single | single | one switch | yes |
| x3-late (beta genuine limit 3 s after its answer) | 1 / 0 | alpha > beta(r) > gamma(r), cont=2 | alpha > beta(r) > gamma(r), cont=2, "switched from claude@beta to claude@gamma" | genuine later limit switches | yes |
| x2-late (2 acc) | 1 / 0 | alpha > beta(r), then "all claude accounts are limited until …" | alpha > beta(r), then "all claude accounts are limited — continuing at HH:MM on claude@beta" (D90 wait) | genuine later limit seen; D90 | yes |
| **live2 / live3** (exact live line `You've hit your 5-hour limit · resets 9:30pm (Asia/Ho_Chi_Minh)`, claude keeps drawing) | 1 / 0 | **no switch and no limit notice for the 16 s the screen was up** in 15 of 16 runs (read only after the harness's teardown Esc stopped the drawing); in 1 run (s1-live2-70) it switched 1 s after the screen because the fake's 0.3 s redraw stalled for over a second under load. The old build switches only when the drawing happens to pause for 1 s | alpha > beta(r), cont=1, "switched from claude@alpha to claude@beta (claude@alpha limited until 21:30)" at every width, 2 and 3 accounts | switch by itself | yes |

Harness-only misses (picker click, fake never got a line), rerun once and fine: after s1-x3-late-60, before s1-x2-late-70. Per-case dirs: round2/t-{before,after}-<case>-<width>/ (fake.log, result.txt, screens).
- 15. Whole package run 1: `1316 passed; 1 failed` = a_later_limit_of_the_new_account_still_switches, timed out waiting for the continue prompt. Cause, in the test: the `stale` AGENT redraws in several writes, and `settle("hit your")` could step the clock before the last write (the input box) landed. That output then made the next read not quiet, so no prompt was typed and nobody stepped again. Fix in the test only: wait for the whole redraw (`redrawn`: the last rows are the empty `❯` and the rule), then the quiet second. Applied to both stale tests (copy round2/ai_switch_tests.rs.pre-flakefix). `cargo test -p vr-ide ai`: 399 passed. Whole package + guard rerun (round2/final.sh).
- 16. Final: whole package via run-heavy (round2/test-pkg.out): lib `1317 passed; 0 failed; 7 ignored` · main 0 · desktop_cli 3 · login_helper 4 · statusline_helper 4 · doc 0; `test exit 0`. Guard as written (round2/guard.out): `cargo fmt --all --check` ok, clippy `Finished dev profile … 3.33s`, `guard exit 0`. The runtime sources are identical (cmp) to round2/limits.rs.fixed / switch.rs.fixed, the code in the replayed binary (built 10:17:01, newer than limits.rs 10:16:20 and switch.rs 11-28 18:49:41). Only the test file changed after the replay. Nothing left running of mine (ps: only another task's vr-remote run).

### Evidence (round 2, trimmed)
- Red stale: `a_limit_line_above_a_later_request_is_no_hit … FAILED left: Some(LimitHit { resets_at: Some(1795791600), sticky: false }) right: None`; `the_old_limit_line_redrawn_after_the_switch_is_no_new_limit … FAILED left: Some("third") right: Some("personal")`; `a_later_limit_of_the_new_account_still_switches … FAILED` (round2/red.out). Green after the fix.
- Red live (no busy read): `a_limit_screen_that_keeps_drawing_still_switches … FAILED … no switch; notices []` (round2/red-busy.out). Green with it.
- Red D90 (mutations from round2/switch.rs.fixed, restored, cmp clean): `filter(|_| false)` -> 4 FAILED (mutation-d90-1.out); no `switch.typed` in the cancel -> the_wait_for_a_reset_ends_when_the_user_types FAILED (mutation-d90-2.out).
- `cargo test -p vr-ide ai`: 399 passed, 0 failed. Whole package and guard: above.
- Replays: round2/replay-before.out, live-before.out, replay-after.out, summary-before.txt, summary-after.txt; table above.
- Format: `rustfmt --edition 2024` on the 4 changed files only.

### Out of scope / open
- The continue prompt after a switch still needs a quiet second with the idle input box (SEC-30, unchanged). If a resumed claude kept drawing, the prompt would not be typed and "… is waiting: type to continue" shows after 30 s. Not seen in any case; claude at an idle box does not animate as far as known.
- D90 waits only when every other account was passed over for its limit. If any account is skipped for another reason (never used, busy, not logged in), the session keeps the old per-account notice and does not wait. Open question for the user: should it wait in that mixed case too? Proposed default: as built.
- D90 timer survives a hidden panel (test) but not an app restart.
- Decision numbering: switch.rs already used "D90" in a comment for the busy-lock record writes; the leader's D90 is the wait-for-reset. Comments added this round say D90 for the wait only.
- Incidents (BASE-51 / COST-8), both repaired, details in steps 2 and 5: two `perl` edits with `|` as delimiter damaged ai_switch_tests.rs (2 stray lines) and switch.rs (doc line 8).

### Reuse (round 2)
| Needed | Looked in | Result |
|---|---|---|
| replay harness | qa-artifacts/A2/qc2 (QC) | copied to round2 (QC folder untouched); added late/live modes, RESET_IN/SEED_IN, Esc, summarize.py, rerun.sh, live.sh |
| switch to the next account at a wait's end | switch::on_limit | split out `move_on`, reused by on_limit and wait_over |
| continue prompt at the reset on the same account | switch::watch (Starting phase) | reused through `Pending::here` |
| dialog detection for Esc | limits::limit_dialog | made pub(super) |
| test agent | ai_switch_tests AGENT | extended (stale, busy, bare) |

### Rule compliance (round 2)
| Rule | Status | Evidence |
|---|---|---|
| USER-7 | pass | live case: the exact live line on a screen that keeps drawing switches by itself, resumes by id and continues (live2/live3 rows, every width, 2 and 3 accounts; red on the installed content); one switch per real limit (stale rows); a genuine later limit still switches (x3-late) |
| D79 | pass | main-session limit screen found while claude keeps drawing (busy read) as well as when quiet; agents case kept (b rows) |
| D90 | pass | wait + continue (f-wait-here, f-wait-other replays; 4 unit tests with injected clock, mutation red); no known reset -> notice only; cancel on input; cap respected (move_on room check, auto-switch off ends the wait); not across restart (noted) |
| AC-20 | pass | e-nosid rows: new conversation + one-line notice; 5-hour/weekly unchanged |
| AC-12 | pass | manual switch path unchanged (menu_switch_* green in whole package); a manual switch cancels a wait |
| D72 | pass | every switch `--resume <id>`, never --continue (fake.log rows) |
| BASE-1 | pass | 4 files, all in the brief's list (+ its tests) |
| BASE-2 | pass | contract change only as D90 states (case f text) |
| BASE-3 | pass | red first for stale and busy; mutation red for D90 (code written before its tests: noted) |
| BASE-4 | pass | trimmed outputs above, full logs in round2/ |
| BASE-5 | pass | builds, whole package and clippy through run-heavy.sh |
| BASE-6 | pass | English, comments say why |
| BASE-7 | pass | no commit |
| BASE-8 | pass | no dependency |
| BASE-9 | pass | screen stays untrusted: busy read needs the same message twice and the same SEC-26 rules |
| BASE-10 | pass | related `ai` runs while iterating; whole package at the end (twice: the first one found a test-sync flake, fixed) |
| BASE-11 | pass | own worktree only, no checkout/stash/reset |
| BASE-12 | pass | scratch in qa-artifacts/A2/round2 |
| BASE-13 | pass | deleted nothing but my own scratch |
| BASE-14 | pass | builds, replays, heavy runs in background, turn ended, no polling loops |
| BASE-15 | pass | stopped only my own task (TaskStop b0zs8nrjl); ps check |
| BASE-16 | pass | Reuse table |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | progress line per step |
| BASE-20 | pass | no removals (old notice path kept for the non-wait case) |
| BASE-21 | pass | session ids redacted when looking at live state; fake ids only |
| BASE-22 | pass | test names follow neighbours |
| BASE-23 | pass | entry paths: stale/no-stale, 2/3 accounts, wait own/other, cancel, no reset, live drawing |
| BASE-24 | pass | no staging/commit |
| BASE-25 | pass | guard as written, exit 0 |
| BASE-32 | pass | D63–D65, D72, D79 kept; D90 implemented |
| BASE-34 | pass | not-run named: real claude resume and live screen (evidence level section) |
| BASE-35 | pass | behaviour change only USER-7 / D90 |
| BASE-36 | pass | auto-switch scope |
| BASE-37 | pass | reporter's live text and flow replayed before (red: no switch) and after on real builds |
| BASE-38 | pass | rustfmt on the 4 changed files only |
| BASE-41 | pass | read-only look at vr-ide's own state (ai-account-state, usage file names/times, the tab's claude pid args and CLAUDE_CONFIG_DIR) and the claude binary's strings; no account folder opened, nothing modified |
| BASE-44 | pass | fake claude drives every changed flow |
| BASE-46 | pass | after replay on the final runtime code (cmp; binary newer) |
| BASE-48 | pass | states quoted from fake.log / result.txt |
| BASE-49 | pass | claude never run |
| BASE-51 | fail→repaired | two perl edits without a prior copy damaged two files; both repaired and checked by full diff; every mutation was done from a copy and restored by cp + cmp |
| COST-1 | pass | heavy via run-heavy.sh |
| COST-3 | pass | no sleep/pgrep polling (driver waits on its PTY) |
| COST-4 | pass | whole package only at the end |
| COST-5 / COST-9 | pass | nothing of mine left running |
| COST-8 | pass (with incident) | Edit tool for code; the perl incidents above |
| COST-10 | pass | related set `ai` (limits_tests, ai_switch_tests, ai_account_tests) |
| COST-13 | pass | scripts in qa-artifacts/A2/round2 |
| COST-16 | pass | full outputs in files, trimmed here |
| COST-22 | pass | worktree target/ and round2 bins kept for QC |
| n-a | n-a | BASE-26..31, 33, 39, 40, 42, 43, 45, 47, 50; COST-2, 6, 7, 11, 12, 14, 15, 17..21: no stack rewrite, shared stack, containers, browser, schema, outward writes, goldens, CI or QC-only duties in this task |

Counts: 52 pass (incl. COST-8 with incident), 1 fail→repaired (BASE-51), 30 n-a.

DONE

## Fix round 3
Brief: CHANGES_REQUESTED on d2f2ad9 (review_A2.md "Fix round 2 review"): (1) a busy read uses up the pending spell, so a limit screen that goes still after a busy period is not read again; (2) the D90 timer runs on `Instant` and fires late after suspend; (3) tests for the Esc branch and the cancel paths; (4) D94: wait also when other accounts were skipped as Busy. Fresh developer; worktree a2-task at 35164c9 (master merged, clean).

### Progress (round 3)
- 1. Read the round-2 notes, the review, D79/D90/D94, USER-7, limits.rs `check`, switch.rs `tick`/`on_limit`/`move_on`/`wait_or_notice`/`wait_over`, the D90 tests and the test AGENT.
- 2. Copies before any edit: qa-artifacts/A2/round3/{limits.rs,switch.rs,ai_switch_tests.rs}.head (BASE-51). Test hooks only (switch.rs `WALL_SKEW`, `wall()`, `State::count_start`, `exact` unwired) + the new tests + AGENT `esc` mode. Red on the round-2 logic (round3/red.out, `55 passed; 8 failed`): a_limit_screen_that_goes_still_after_a_busy_spell_still_switches `the still screen was not read again; notices []` (finding 1); the_wait_for_a_reset_follows_the_wall_clock, the_wait_for_another_accounts_reset_follows_the_wall_clock, the_limit_dialog_is_closed_with_esc_at_the_reset (`timed out: Esc read`: the wall clock is past the reset, the loop's clock is not) (finding 2); all_limited_but_a_busy_account_still_waits_for_the_earliest_reset `no other claude account can be used now (… claude@third: busy …)` (D94). Three more failed on their own setup (manual switch: `third` was free; replaced run: log read too early; cap: the seeded starts were "right after the switch"); setups corrected.
- 3. Fixes applied with round3/fix.pl (exact-string, once-only replacements; copies round3/{limits,switch}.rs.pre-fix): limits.rs busy branch keeps the spell open; switch.rs wall-clock wait, `exact`, D94. Related run started.
- 4. Green: `cargo test -p vr-ide --lib -- ai_switch_tests limits` -> `99 passed; 0 failed` (round3/green.out). One more test-setup miss on the way (the wall-clock test's own reset was later than `personal`'s; fixed in the test).
- 5. Added the_wait_uses_the_reports_second_of_the_shown_reset (+ test hook `State::waits_until`). Mutation proof for the tests of code that already existed (round3/mutate.pl on a copy; restored by cp, `cmp` clean): M1 only typing ends the wait, M2 no Esc, M3 a switch start is not counted, M4 `exact` not used -> `4 passed; 7 failed` (round3/mutation-r3.out): the four cancel tests, the Esc test, the cap test and the report-second test FAILED; the four untouched ones pass.
- 6. Related: `cargo test -p vr-ide --lib -- ai` -> `423 passed; 0 failed` (round3/related.out). rustfmt on the 3 changed files only.
- 7. Replay harness: qc3's drive.py/check.py/fakebin copied to round3/h (QC folder untouched); fake gets a `still` mode (draws 2-4 s, then the limit screen in one frame, then nothing); r3.sh runs the brief's case groups.
- 8. Debug build of the worktree: round3/bin/vr-ide 12:27:22 (`Finished dev profile … 4m 39s`, build exit 0), newer than limits.rs 12:13:39 and switch.rs 12:20:57. Replay group `still` started 12:27:27 on qc3/vr-ide (before = d2f2ad9) and on round3/bin (after), 20 runs each.
- 9. Group `still` done (12:27-12:34; round3/still-{before,after}.out, case dirs round3/h/t-*): before (d2f2ad9 build) 11/20 PASS: in 9 runs no switch for the whole 13-14 s the still limit screen was up (it came only after the harness's teardown Esc, cont=0); after 20/20 PASS, switch 1-2 s after the limit screen (17 x 1 s, 3 x 2 s), 47 and 100 columns, 2 and 3 accounts, STALE 1/0. Groups live, single, d90 started on round3/bin.
- 10. Coordinator's note (ai_tests::ai_limit_without_a_reset_is_recorded_for_an_hour failed once in a full run under load, the `assert_ne` on `limited_until`): read the test, `act`, `Record::apply`, `record_guess`. Round 3 does not touch that path: the limits.rs change is two assignments inside the busy-read branch, which runs only after 2 s of output with no quiet second on the injected clock; this test's spells are 1 s long (passes at +0/+1, +5/+6, +10/+11 s), and the record code is unchanged. No cause found in the time given (not explained by round 3, not made worse by it as far as the code shows): for the `assert_ne` to fail after `!got.guessed` passed, the shown reset (next 3pm) would have to equal the guess (`now + 3600`) to the second, i.e. the first event recorded at 14:00:00 local. The test passed in this round's related runs (423 passed) and is watched in the whole-package run below.
- 11. Groups live, single, d90 done (12:32-12:37; round3/{live,single,d90}-after.out): live 20/20 PASS (10 at 47, 10 at 100; switch 1-5 s after the limit screen: two reads 2 s apart while it draws); single switch at 47: 2 and 3 accounts, STALE 1/0: 4/4 PASS (`alpha > beta(r)`, cont=1); D90 wait-here PASS (`continuing at 12:36 on claude@alpha`, Esc, `its limit has reset; continuing`, cont=1, same run) and wait-other PASS (`continuing at 12:36 on claude@beta`, `alpha > beta(r)`, cont=1). Replay time in all: about 10 minutes. Whole package + guard started (round3/final.sh).
- 12. Final (round3/final.sh): whole package via run-heavy `cargo test -p vr-ide`: lib `1483 passed; 0 failed; 7 ignored`, the other targets 0 / 3 / 4 / 7 / 4 / 0 passed, `test exit 0` (round3/test-pkg.out; ai_limit_without_a_reset_is_recorded_for_an_hour ok). Guard as written, last: `cargo fmt --all --check` ok, clippy `Finished dev profile … 23.04s`, `guard exit 0` (round3/guard.out). limits.rs and switch.rs `cmp`-identical to round3/*.fixed (the code in the replayed binary). `ps`: no process of round3 or the fake left. The "## Rule compliance" table at the top now holds this round (old one kept in round3/04_dev_A2.md.pre-table); `rule-checks.sh notes-table … BASE-1..51 COST-1..23` -> `BASE notes-table ok`, exit 0.

### Findings (round 3)
1. [major] busy read uses up the pending spell: **fixed**. limits.rs `check`, busy branch: `pending = true`, `pending_since = Some(now)`. The still screen gets its quiet read (limit seen once, or a login screen, D64); a screen that keeps drawing gets the next busy read 2 s later, as before. Test a_limit_screen_that_goes_still_after_a_busy_spell_still_switches (output at 0 / 0.7 / 1.4 s, the limit screen read at 2.1 s, then still): red `the still screen was not read again; notices []`, green.
2. [major] D90 timer on `Instant`: **fixed**. switch.rs `wait_over` ends the wait when `wall() >= reset + RESET_MARGIN`; `Wait::at` (loop clock) stays as a second trigger for a wall clock set back. `wall()` is `usage::now_secs()` (plus a thread-local skew in tests only). The own-account reset is taken to the second from the run's report when a window of it resets within a minute of the shown time (`exact`). Tests the_wait_for_a_reset_follows_the_wall_clock, the_wait_for_another_accounts_reset_follows_the_wall_clock (wall clock jumps, loop clock moved 1.1 s: red `timed out`, green), the_exact_reset_of_the_report_is_preferred, the_wait_uses_the_reports_second_of_the_shown_reset.
3. [minor] tests: **fixed**. the_limit_dialog_is_closed_with_esc_at_the_reset (AGENT `esc` keeps the dialog until one key is read; log `key work 1b`, then the prompt); the_wait_for_a_reset_ends_at_a_manual_switch, …_when_auto_switch_is_turned_off, …_when_the_run_exits, …_when_the_run_is_replaced; a_resume_at_another_accounts_reset_counts_towards_the_cap. On the cap: a wait can only be armed while the session has room, and no start can happen during a wait without ending it, so the cap cannot newly refuse the resume at the reset; what the test proves is that this resume counts as a start (2 starts before, the resume is the 3rd, the next limit gives the cap notice and no 4th start). The four non-typing cancel conditions overlap (a manual switch also changes the pid; a replaced run was first an exited one), so the mutation removes all four together.
4. D94: **built**. `wait_or_notice`: accounts skipped as `Skip::Busy` no longer stop the wait. Tests all_limited_but_a_busy_account_still_waits_for_the_earliest_reset (red: `no other claude account can be used now (… claude@third: busy …)`), an_unused_account_among_the_limited_ones_does_not_wait (other reasons keep the old notice).

### Changes (round 3)
- crates/vr-ide/src/ai/limits.rs: busy branch of `check` keeps the spell open (2 assignments + comment; doc of `check`).
- crates/vr-ide/src/ai/switch.rs: `wall()` (+ test-only `WALL_SKEW`), `exact()`, `wait_over` due check by wall clock, `on_limit`/`wait_over` pass `wall()` to `move_on`, `wait_or_notice` takes `Skip::Busy` and the exact own reset; test-only `State::count_start`, `State::waits_until`; docs.
- crates/vr-ide/src/ai_switch_tests.rs: AGENT `esc` mode, `Env::asleep`, 13 new tests, wall skew reset in `setup_tool`.

### New states (round 3)
No new state, thread or cached value. Changed: a busy read leaves `pending` set. Quit/close: per run, reset by `Watch::restarted`. Input: unchanged filters. A screen that never settles: read every 2 s as before (pending_since moves on each read). A run that exited: the pending flag is dropped at the next due read (`!s.running()`), as before. The wait's due time now follows the wall clock: a clock set forward ends it early (then `choose` checks the accounts again against the same clock; the own account gets one continue prompt), a clock set back leaves the loop-clock trigger.

### Replay table (round 3, `vr-ide --tui` debug builds, fake claude; before = qc3/vr-ide (d2f2ad9), after = round3/bin/vr-ide 12:27:22)
| group | runs | before | after |
|---|---|---|---|
| still-after-busy (draw 2-4 s, limit screen in one frame, then nothing), 47 and 100 cols, 2/3 accounts, STALE 1/0 | 20 + 20 | 11/20: 9 runs with no switch for the 13-14 s the screen was up | 20/20, `alpha > beta(r)`, cont=1, switch 1-2 s after the screen |
| live (exact live line, keeps drawing), 10 at 47, 10 at 100 | 20 | (round 2: PASS) | 20/20, switch 1-5 s after the screen |
| single switch at 47, 2 and 3 accounts, STALE 1/0 | 4 | (round 2: PASS) | 4/4, one switch, cont=1, no "all limited" |
| D90 own account (reset in 75 s) at 47 | 1 | (round 2: PASS) | PASS: `continuing at 12:36 on claude@alpha`, Esc, `its limit has reset; continuing`, cont=1, no new run |
| D90 other account (resets in 75 s) at 47 | 1 | (round 2: PASS) | PASS: `continuing at 12:36 on claude@beta`, `alpha > beta(r)`, cont=1 |

### Evidence (round 3, trimmed)
- Red (round3/red.out): `test result: FAILED. 55 passed; 8 failed` (5 for the findings, 3 test-setup misses corrected).
- Green: `ai_switch_tests limits`: `99 passed; 0 failed`; `ai`: `423 passed; 0 failed` (round3/related.out).
- Mutation (round3/mutation-r3.out): `4 passed; 7 failed`; restored, `cmp` clean.
- Whole package: `test result: ok. 1483 passed; 0 failed; 7 ignored`; `test exit 0`. Guard: `guard exit 0`.
- `ps -eo pid,etime,args | grep -E 'round3|fakebin'`: empty.

### Out of scope / open (round 3)
- Not run: real claude at a real limit, and a real suspend/resume (the wall-clock jump is injected in tests; the 75 s D90 replays run in real time without a suspend).
- D94 as decided covers `Busy` only. In the code `Busy` means the account's hold was refused because another window is removing or setting it up; several sessions can share one account (the hold is shared), so "one tab per account" does not by itself make an account Busy. Accounts never used, not shared, not ready or not logged in still give the per-account notice and no wait.
- Another account's reset is known only to the minute (from the state file) plus the 30 s margin. If its real reset is later in that minute, the resumed run meets the limit again within a minute of the switch and stops at "hit its limit right after the switch; not switching again". The own-account path uses the report's second when known.
- Login screen after a busy spell (D64): fixed by the same two lines; no test of its own (the AGENT has no mid-run login screen).
- The live case takes up to about 5 s to switch (two reads 2 s apart while claude draws), unchanged from round 2.
- Coordinator's flaky test: see step 10.

### Reuse (round 3)
| Needed | Looked in | Result |
|---|---|---|
| replay harness | qa-artifacts/A2/qc3 | copied to round3/h; `still` fake mode, r3.sh, delay.py added |
| wall clock | ai/usage.rs `now_secs` | reused through `switch::wall()` |
| D90 test helpers | ai_switch_tests.rs `seed_limit`, `limit_until`, `menu_choose`, `rerun`, `slash` | reused; `waiting_here`, `Env::asleep` added |
| busy account in a test | `accounts::hold_exclusive` (no_usable_account_names_each_reason) | reused |

DONE (round 3)

## Fix round 4 (escalation)
Brief: CHANGES_REQUESTED on aba6481 (review_A2.md "Review round 3"): (1) [major] a run continued on its own account (D90 `here`) that meets the limit again stops with no notice; (2) [minor] the wait notice says "all accounts are limited" when others were only busy (D94); (3) [minor] tests for the wall clock set back and for a login screen after a busy spell. Worktree a2-task at aba6481, clean.

### Progress (round 4)
- 1. Read the round-3 review, the round-3 notes, D90/D94, switch.rs `tick`/`on_limit`/`move_on`/`wait_or_notice`/`wait_over`/`watch`/`start`, limits.rs `check`/`act`/`typed_input`/`find_limit`/`parse_when`/`on_report`, the i18n module and the D90 tests. Copies before any edit: qa-artifacts/A2/round4/{limits.rs,switch.rs,ai_switch_tests.rs,en.toml,vi.toml}.head (BASE-51).
- 2. Tests first (ai_switch_tests.rs; AGENT gets an `again` flag: the continue prompt is answered with the request and a limit line of its own; and a `relogin` command). Red on aba6481 (round4/red.out, `65 passed; 6 failed`): a_limit_after_the_continue_on_the_own_account_is_a_new_event `the second limit went unsaid; notices [… "claude@work: its limit has reset; continuing"]`; a_longer_window_still_blocking_after_the_reset_gives_a_new_wait `no new wait after the second limit … left: None`; continues_on_the_own_account_count_towards_the_cap (no second wait); the two wording tests (D94 notice, vi). a_login_screen_… failed on its own assertion form (a not-working entry is dropped from the state file; corrected to `get(..).is_some_and(works)`). The two clock-set-back tests pass on aba6481 (they test code that exists): proven by mutation, step 6.
- 3. First fix as the reviewer wrote it (`limit_seen = false` when `watch` types the prompt for `here`; round4/fix.pl). Checked the reasoning by running it: NOT safe as written. all_limited_waits_for_the_reset_then_continues turned red (`assertion failed: !waiting()`): the old limit line was still the last content above the input box after the prompt (the prompt only echoed under the box), so the first read after the prompt took the OLD line for a new limit and armed a second wait while the run was answering. "The old line sits above the new request" holds only once the tool has moved the prompt into its transcript; a prompt still in the input box, or queued while background tasks run, leaves the old line in place.
- 4. Fix as built (round4/fix.pl + fix2.pl with fix2-limits.txt/fix2-switch.txt): `limit_seen` is left alone. `watch` records the start of the typed prompt (`Watch::continued_with`); a read that finds a limit line while the old event is still current counts it as a new event only when no row with that prompt lies under it (`limits::after_prompt`; prompt nowhere on screen: new, since silence is the worse mistake). `act` then re-arms the switch (`State::new_event`) and runs the usual path: `on_limit` -> `move_on` -> next account, new wait, or the notice. Each continue typed at a reset is pushed to `switch.times` (SEC-29 cap); `State::continued` keeps the "right after the switch" stop for real switches only. Wait notice moved to the i18n catalog (`ai_switch.wait_all_limited`, `ai_switch.wait_none_free`, en + vi).
- 5. Green after the fix as built: `cargo test -p vr-ide --lib -- ai_switch_tests limits i18n` -> `138 passed; 0 failed` (round4/green.out). New tests: ai_switch_tests a_limit_after_the_continue_on_the_own_account_is_a_new_event (wall clock jumped forward -> "all claude accounts are limited", prompt typed once, nothing more after), a_longer_window_still_blocking_after_the_reset_gives_a_new_wait (7-day window full -> new wait for the other account, then resumed there), continues_on_the_own_account_count_towards_the_cap (3 continues, then auto-switch off with its notice, no 4th prompt), the_wait_for_a_reset_ends_by_the_loops_clock_when_the_wall_clock_was_set_back, the_wait_for_another_accounts_reset_ends_by_the_loops_clock_too, a_login_screen_that_goes_still_after_a_busy_spell_is_read (D64), the_wait_notice_is_translated_and_true_for_a_busy_account; limits_tests a_limit_line_is_new_when_no_continue_prompt_lies_under_it. Changed: all_limited_but_a_busy_account_… expects "no other claude account is free — continuing at …".
- 6. Mutation proof (round4/mutate.pl, mutation.sh -> mutation-r4.out; source restored from round4/{switch,limits}.rs.fixed, `cmp` clean): M1 `&& now < w.at` removed -> 4 FAILED (incl. the clock-set-back test); M2 `wall().max(w.reset)` -> `wall()` -> 2 FAILED; M3 round-3 busy-branch lines removed -> 2 FAILED (the login test and the still-limit test); M4 continue not counted -> the cap test FAILED; M5 every line after a prompt is new -> 2 FAILED (the unit test and all_limited_waits_for_the_reset_then_continues).
- 7. Replay harness prepared in the scratchpad only (a2r4/h: drive.py, check.py, fakebin copied from round3/h; fake mode `relimit` = limited again 2.5 s after the continue; check kinds relimithere/relimitother; r4.sh). NOT run.
- 8. STOPPED: the ai-dev-team guard denied the command that wrote round4/{related-build.sh,replay.sh,final.sh} (replay.sh ran its three groups with a trailing `&` + `wait`; BASE-14). Nothing of that command was written or run. Per the brief no other route was tried.

### State at the stop (round 4)
- Worktree a2-task, HEAD aba6481, unstaged: ai/limits.rs, ai/limits_tests.rs, ai/switch.rs, ai_switch_tests.rs, i18n/en.toml, i18n/vi.toml. rustfmt run on the changed .rs files.
- Not done: related run with the `ai` filter; whole package via run-heavy; debug build; replays (D90 own-account group, "own account still limited after the wait" group, before = round3/bin); guard (fmt + clippy); the round-4 "## Rule compliance" table (the table above is still round 3's).
- Nothing left running (`ps` for a2r4/fakebin/cargo test: empty).

### Open points (round 4)
- The reviewer's fix as written is unsafe (step 3); the built rule is positional. Its fallback: a limit line with the prompt nowhere on screen counts as new.
- The cap notice still reads "3 account switches in 30 minutes" when some of the three were continues typed at a reset.
- A user who types by hand at the limit, with the tool drawing without a quiet second until it is limited again, still gets no new event (busy reads do not end the old event); not in this round's findings.

### Resumed after the leader's decision (round 4)
- 9. Leader: the stop was right; replay groups in parallel through `xargs -P`, no `&`/`wait`. round4/{related-build.sh,replay.sh,final.sh} written that way. The cap notice wording is a hard-coded `format!` with tests on its text, not a one-line i18n change: listed, not changed.
- 10. Related: `cargo test -p vr-ide --lib -- ai` -> `431 passed; 0 failed` (round4/related.out). Debug build via run-heavy: round4/bin/vr-ide 13:02:01, `build exit 0` (round4/bin/build.out).
- 11. Replay group d90 (after) done 13:04:13: wait-here PASS (`continuing at 13:03 on claude@alpha`, Esc, `its limit has reset; continuing`, cont=1), wait-other PASS (`alpha > beta(r)`, cont=1).
- 12. Replay group relimit (before = round3/bin, aba6481) done 13:06:49: here FAIL and other FAIL, both cont=1 and no notice after `claude@alpha used 100% of its 5-hour limit`: the silent stop of the finding, on a real build.
- 13. Replay group relimit (after) done 13:06:51: here PASS (second notice `continuing at 13:05 on claude@alpha`, second Esc and prompt, cont=2, the fake answers); other PASS (after the second limit until 15:04: `continuing at 13:05 on claude@beta`, then `alpha > beta(r)`, cont=2). Case files copied to round4/h/t-*.
- 14. Final (round4/final.sh): whole package via run-heavy `cargo test -p vr-ide`: lib `1491 passed; 0 failed; 7 ignored`, other targets 0 / 3 / 4 / 7 / 4 / 0 passed, `test exit 0` (round4/test-pkg.out). Guard as written, last: `guard exit 0` (round4/guard.out). Source `cmp`-identical to round4/*.fixed; `ps`: nothing of round 4 left.

### Findings (round 4)
1. [major] silent stop after a continue on the own account: **fixed**, by a positional rule rather than the reviewer's reset (steps 3-4).
2. [minor] wait notice with a busy account: **fixed** (`ai_switch.wait_none_free`, en + vi).
3. [minor] missing tests: **added** (clock set back for own and other account, login screen after a busy spell); mutation M1-M3 fail them.

### Changes (round 4)
- crates/vr-ide/src/ai/limits.rs: `find_limit_at` (row of the message), `after_prompt`, `PROMPT_MARK`, `Watch::after_prompt` + `continued_with`, `Seen::again`, `act` takes a limit line after the typed prompt as a new event.
- crates/vr-ide/src/ai/switch.rs: `watch` marks the continue typed at a reset and counts it in `times`; `State::continued`, `State::new_event`; `on_limit` skips the "right after the switch" stop after such a continue; wait notice from the catalog, true for a busy account.
- crates/vr-ide/src/i18n/{en,vi}.toml: `[ai_switch] wait_all_limited, wait_none_free`.
- crates/vr-ide/src/ai_switch_tests.rs (7 new tests, 1 changed, AGENT `again`/`relogin`), crates/vr-ide/src/ai/limits_tests.rs (1 new test).

### New states (round 4)
`Watch::after_prompt` (per run; cleared by the next event, by a read with no limit line after input, by `restarted`) and `State::continued` (cleared by the next switch start). Not kept across an app restart. A screen that never settles: unchanged busy reads. Quit/close: dropped with the session.

### Replay table (round 4, `vr-ide --tui` debug builds, fake claude at 47 columns; before = round3/bin (aba6481), after = round4/bin 13:02:01)
| group | runs | before | after |
|---|---|---|---|
| D90 own account (reset in 75 s) | 1 | (round 3: PASS) | PASS, cont=1 |
| D90 other account (resets in 75 s) | 1 | (round 3: PASS) | PASS, `alpha > beta(r)`, cont=1 |
| own account limited again after the wait, new reset in 75 s | 1 + 1 | FAIL: cont=1, no notice, no wait | PASS: second wait, cont=2 |
| own account limited again for 2 h, other accounts reset earlier | 1 + 1 | FAIL: cont=1, no notice, no wait | PASS: waits for beta, `alpha > beta(r)`, cont=2 |

### Evidence (round 4, trimmed)
- Red: `test result: FAILED. 65 passed; 6 failed`. Green: `138 passed; 0 failed`. Related: `431 passed; 0 failed`.
- Mutation: M1 4 FAILED, M2 2, M3 2, M4 1, M5 2; `restored: cmp clean`.
- Whole package: `test result: ok. 1491 passed; 0 failed; 7 ignored`; `test exit 0`. Guard: `guard exit 0`.

### Out of scope / open (round 4)
- Not run: real claude at a real limit; a real wall-clock jump (injected in tests).
- The cap notice reads "3 account switches in 30 minutes" also when some of the three were continues typed at a reset.
- A limit line with the prompt nowhere on the screen counts as new: a possible spare notice or wait, chosen over silence.
- A user typing by hand at the limit while the tool draws without a quiet second until it is limited again still gets no new event.

### Reuse (round 4)
| Needed | Looked in | Result |
|---|---|---|
| replay harness | qa-artifacts/A2/round3/h | copied to the scratchpad a2r4/h; `relimit` fake mode, two check kinds, r4.sh added |
| interface text | i18n module (`App::tf`) | reused; two catalog entries added |
| test helpers | ai_switch_tests.rs `waiting_here`, `seed_limit`, `limit_until`, `Env::asleep`; limits_tests.rs `claude_screen` | reused; `limited_again`, `full_until` added |
| SEC-29 cap | switch.rs `times`, `room`, `turn_off` | reused for the continue typed at a reset |

DONE (round 4)
