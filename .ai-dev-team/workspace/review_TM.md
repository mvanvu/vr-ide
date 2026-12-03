# Review TM — Team monitor notice + indicator; Start Team in the focused plain claude session

Scope: `git -C .claude/worktrees/ws2-tm show 3524dc3` (one commit over master 98d1e8a). Read by reading only; no cargo command run (USER-20).

Tools available to me: Read, Bash (read-only git/grep), Write (this verdict only), Skill, SendMessage, SubagentHandback.

## Findings

**[major] crates/vr-ide/src/ai/switch.rs:1074-1078, 1153-1166, 1211-1215 — a failed promote leaves a dead team tab that later resumes as a leader that never got the prompt (AC-T2 "no silent half-mode")**
Scenario: `start()` sets `s.team = true` as soon as the old run ends. If the copy check fails (plugin download error, last busy answer), or `start_program` fails, the `ensured`/`run` Err branches show `AI: Start Team: <error>` but leave `s.team = true`. The user presses Enter. `restart_in` resumes the same conversation by id as a team run (`--plugin-dir`, grant), and nothing types `/ai-dev-team:dev-team`. The result is a "team" tab whose model never loaded the leader skill, with no notice. Session restore does the same thing, because `s.team` is persisted. One cheap precondition is also checked too late. With `team.plugin_repo` unset, `check()` fails at team_start.rs:523 only after to_team (team_start.rs:234 → switch.rs:985) has already killed the user's working session. Today's new-tab flow loses nothing in that case. When the check fails synchronously, the `team.in_place` info ("becomes the team leader") is also posted after the error.
Fix: in the promote failure branches, set `s.team = false` and `s.run = None` so the tab goes back to an ordinary tab, or better, have code restart it at once as the ordinary run on the same id. Check `plugin_source(app)` (and anything else that can be checked synchronously) inside `in_place`/`to_team`, before calling `hang_up`. If the tab must stay a team tab, store a "leader prompt still owed" flag so the next resumed start types `TEAM_PROMPT`.

**[major] crates/vr-ide/src/ai/switch.rs:985 — USER-13 / BASE-16: Start Team kills a claude that is mid-turn; the existing idle-point restart is not reused**
Scenario: the user opens the palette while claude is running a tool or writing files and picks Start Team. `to_team` hangs up at once and force-kills after 5 s. The running turn is lost and edits can be left half-applied. The project already has a deterministic "restart at the next idle point" mechanism: `ai/restart.rs` (P4-6) together with `claude_screen::idle` (claude_screen.rs:256).
Fix: start the Ending phase only when `claude_screen::idle(s, now)` holds, following restart.rs. Until then the promote waits as a pending state (shown by a notice, with `promoting()` already true), then hangs up.

**[major] crates/vr-ide/src/ai/switch.rs:485-494 (and 1416-1448 via the D90 wait) — USER-13: a usage limit during the promote drops the team prompt, and the switch types the continue prompt instead**
Scenario: Start Team is pressed on a session whose account is at or near its limit. The resumed team run shows the limit, so `tick` drops the promote pending and posts `in_place_type`. `on_limit` → `move_on` then builds a `team: false` Pending, so the next account's run gets `ai_auto_switch_prompt` ("continue") typed in place of `/ai-dev-team:dev-team`. The same happens at a D90 reset (`here: true`). If the user is away (USER-7), the conversation goes on as a plain chat in a team tab, and the leader never starts until the user comes back and types it. Code knows the prompt is still owed.
Fix: carry `team` (meaning the prompt is still owed) into the Pending that `move_on`/`wait_over` create for that session, and in `watch` choose `TEAM_PROMPT` over the continue prompt when it is set. Add a test with a limit hit during the promote.

**[major] crates/vr-ide/src/ai_switch_tests.rs:3793-3975 — the promote's failure branches have no tests**
Only the happy path, the no-id path and the eligibility fallbacks are covered. None of these has a test: the old run does not end (`in_place_not_ended`, tab stays plain), the check or start fails (`team.start_failed` and the resulting tab state), the user typed first, a dialog or login screen shows (prompt not typed, warning), a limit hits during the promote, the tab is closed mid-promote, the condition "a running team tab of that folder → new-tab flow", or the new leader grant bound to the new child (`team_grant` set, pid ≠ old). The doc comment at 3821 says "a later switch keeps it one", but the test never runs a switch.
Fix: add these tests, at least not-ended, check failure, typed-first, limit-during-promote and a running team tab of the same folder. Make the doc comment match the test (or run a switch in it).

**[minor, uncertain] crates/vr-ide/src/ui/status_bar.rs:141 — the monitor mark takes the right end before the attention badge does**
Scenario: at 17-20 columns, ` MON ` (5 cells) leaves less than the 16 cells the compact attention badge needs, so the badge for a session that needs the user disappears while the monitor mark stays. At 42-51 columns the full mark also pushes the badge from its full form to its compact one. This is major if vr-ide supports widths under 21 columns; I have not seen a stated minimum.
Fix: compute the badge first and draw the monitor mark only in the width the badge leaves, so the attention badge wins.

**[minor] crates/vr-ide/src/ai/monitor_tab.rs:554 — a poll that changes `shows_on` does not request a redraw**
After a restart, the first poll reads ON, but `poll` returns true only while the Monitor view is open. The mark therefore appears only at the next redraw that something else causes. Fix: also return true when `mon_watch.shows_on(repo)` changed during that poll.

**[minor] crates/vr-ide/src/ai/switch.rs:1157-1163 — the last busy answer of a promote's copy check says "switch to <account> failed … the conversation is stopped"**
That is the switch wording, not a Start Team one. Fix: give the promote a busy text of its own.

Type check of the two edits made after the compile (`ensured`/`run` Err branches), done by reading: `tf(&'static str, &[(&str, &dyn Display)])` with `&e: &String` coerces through the tuple/array literal, the same shape as team_start.rs:878. `app.error(app.tf(..))` is a two-phase borrow, and `s` is not used after the `tf` calls. All `if` branches are `String`. I see no compile problem.

## Files read
- crates/vr-ide/src/ai/monitor_tab.rs — read (diff + poll/refresh)
- crates/vr-ide/src/ai/switch.rs — read (diff + State/Pending, tick, wait_over, advance, start, ensured, run, watch, next_after_login)
- crates/vr-ide/src/ai/team_start.rs — read (diff + start, Ready, check, run_active, finish)
- crates/vr-ide/src/ai_switch_tests.rs — read
- crates/vr-ide/src/commands/team.rs — read
- crates/vr-ide/src/i18n/en.toml — read
- crates/vr-ide/src/i18n/vi.toml — read
- crates/vr-ide/src/ui/status_bar.rs — read (diff + render, attention::badge)
- docs/commands.md — read
- docs/team.md — read
- Followed: ai/mod.rs restart_checked/restart_in, grant binding in start_program; ai/restart.rs header; event_loop.rs poll caller.

## Rule check TM
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 10 files, all in the board row's scope |
| BASE-2 | n-a | no API contract |
| BASE-6 | pass | English comments explaining why; no bug history |
| BASE-7 | pass | commit 3524dc3 by mvanvu, imperative, no AI trailer |
| BASE-8 | n-a | no dependency change |
| BASE-9 | pass | `@account` still goes through `accounts::validate` + named list (team_start.rs:213-224) |
| BASE-12 | n-a | no other repository |
| BASE-16 | fail | idle-point restart (ai/restart.rs, claude_screen::idle) not reused — finding 2 |
| BASE-20 | pass | changed i18n values keep their keys; en/vi parity of the new keys |
| BASE-21 | n-a | no secrets in output |
| BASE-22 | pass | new keys follow `[team]`/`[orch_monitor]` neighbours |
| BASE-23 | pass | palette `ai.start_team` and `/team` both enter `team_start::start` |
| BASE-25 | n-a | USER-20 batch mode: guard at the batch gate |
| BASE-26..28, 30, 33, 36, 37, 39, 42, 44, 46..48, 52, 53 | n-a | not exercised (no rewrite, shared data, third-party code, schema, test settings, fake adapter, runtime evidence, fixed value, request closure; the monitor switch has no expiry) |
| BASE-32 | pass | D-WS2-5 kept (notice text, right-end mark, no new row); D-WS2-6 kept through AC-T2's named fallback (restart with resume); the extra "no running team tab of that folder" condition is documented |
| BASE-35 | fail | USER-13 fail — findings 2, 3 |
| BASE-38 | pass | diff is rustfmt-shaped; only changed files touched |
| BASE-45 | pass | AC-T1/AC-T2 texts match 01_spec-ws2.md:37-38 |
| BASE-55 | n-a | TUI; flows covered by the PTY integration tests (project practice) |
| AC-T1 | pass | toggle notices `Team monitor: ON/OFF` (en.toml); `indicator`/`render_monitor` follow `shows_on`; first poll after a restart reads the store (redraw caveat — finding 6); test `team_monitor_toggle_says_on_and_off_…` (runs at the gate) |
| AC-T2 | fail | happy path correct (same tab, `--resume <id>`, prompt typed once at Ready, grant issued for the new child in start_program and the old one retired); a failed promote and a limit during the promote end in a team tab without the leader prompt — findings 1, 3 |
| D-WS2-5 | pass | status bar right end, no new row, all focus states |
| D-WS2-6 | pass | eligibility in `in_place` (code-decided); otherwise today's flow (test `…keeps_the_new_tab_flow…`) |
| USER-13 | fail | hang-up timing and the owed team prompt after a limit switch are left to the user — findings 2, 3 |
| USER-7 | pass | a promoted tab switches like any team tab (`s.team` → `Then::Switch` on the pinned run); `limit_seen` is reset after the restart, so the next limit is a new event |
| USER-20 | pass | reviewer ran no cargo; developer ran one `cargo check` (notes) |

Self-attested (not checked): BASE-3, 4, 5, 10, 11, 13, 14, 15, 17, 18, 19, 24, 29, 31, 34, 40, 41, 43, 49, 50, 51, 54; COST-*. Project files written by this reviewer: none (only this verdict in $TEAM_WS).

CHANGES TM — 0 blocker, 4 major, 3 minor

## Re-check (fix round 1)

Scope: `git -C .claude/worktrees/ws2-tm show c3908d5`. Read only, no cargo (USER-20). Files read: ai/switch.rs, ai/team_start.rs, ai/restart.rs, ai/monitor_tab.rs, ui/status_bar.rs, ai/team_native_tests.rs, ai_switch_tests.rs (new test names and bodies), commands/team.rs, i18n en/vi, docs/team.md. Followed: claude_screen::idle/footer_idle, restore::capture.

Earlier findings:
- M1: fixed. The plugin source is checked before `to_team` (team_start.rs:235). `s.team` is set only in `promoted()`. Every promote failure after the run has ended goes through `promote_failed`: pending dropped, `team=false`, `run=None`, own hold kept, the error plus `in_place_back` shown, and `restart::start_again` brings back the ordinary run. `in_place` is now posted before the start runs.
- M2: fixed as asked. `Phase::Idle` uses `claude_screen::idle` and `restart::READ_GAP` (BASE-16). A limit or an exited run hangs up at once. `ending()` covers Idle, so a limit is not acted on twice.
- M3: fixed. `owed` goes from Pending to State in `tick`, then into `move_on`/`wait_over` (including the own-account D90 reset). `watch` types TEAM_PROMPT in place of the continue prompt. Every drop path warns: `owed_left`, a cleared wait, an exited run, PROMPT_WAIT, a dialog, typed first, a write error, login cap or no account left. The id-less new conversation gets the prompt in argv.
- M4: fixed. 8 new tests in ai_switch_tests.rs (4002-4258) plus the grant test in team_native_tests.rs (new pid, `grant.bound`, `assert_native`). The doc comment now matches.
- The three minors are fixed: the badge is computed first and the mark gets only what is left; `poll` returns true when `shows_on` flips; a promote's last busy answer uses its own text, `team.promote_busy`.
- Type check by reading: the new arms (`Err(e) if p.team`) bind correctly. `app.t(..).to_string()` and `tf` both yield `String`. In `ensured`, `s` is not used after `promote_failed(app, ..)`. The developer's compile check ran after all of these edits (notes, check-r1.log).

The developer's open items:

**[major] switch.rs:239-260 (`idle_point`) + team_start.rs:520-527 (`starting_new`) — a promote that never reaches idle waits forever and blocks every Start Team in the window (open item 2: major for this task)**
`claude_screen::idle` is an allow-list. A draft left in the input box (`input_empty` false), any footer row it does not know (a background-shell pill, a notice, a row cut short by a narrow panel, new claude wording) or a scrolled-back screen all count as "not idle". Scenario: the user starts typing a message, opens the palette and picks Start Team. One "once its current turn is over" notice appears, then nothing happens, for ever. Every later Start Team in this window, for any folder, answers "the team is already starting", because `promoting()` makes `starting_new` true. The only ways out are quitting claude or closing the tab, and nothing tells the user either. This round introduced the stuck control, and code can end it without a new key (USER-5, USER-13).
Fix: bound the wait. After a fixed time with no idle point (in the spirit of restart.rs's RESTART_NOTICE, but shorter, e.g. 2 min), drop the promote with a notice ("<who> did not become idle (a draft or background task?); it stays an ordinary session; Start Team again when it is idle"). Also, while a promote waits for idle, make a second Start Team on that tab say it is waiting for idle, not "already starting". Optionally that second Start Team could hang up now: same command, no new key. Add a test: input box with a draft → given up after the bound, Start Team usable again.

**[major] ai/restore.rs capture (`kind: if s.team`) — the owed team prompt lives only in memory; quitting vr-ide while it is owed restores a "team" tab whose leader never started, with no notice (open item 1: major for this task, cheap fix)**
Reachable state: Start Team on an account at its limit with every other account limited too. The team run meets the limit, `owed` sits in `State` during the D90 wait (hours), and the user closes vr-ide for the night. Session restore reopens it as a team tab by `--resume` and nothing types `/ai-dev-team:dev-team`. The tab is labelled `team`, but it is a plain conversation with team tools. That is AC-T2's "silent half-mode", and the same thing happens if the user quits during the seconds between `promoted()` and the prompt. The developer's reason (the session file schema is not this task's) does not apply, because no schema change is needed.
Fix: in `restore::capture`, save a tab whose team prompt is still owed (`State.owed`, or a pending with `owed`; add a small `State::owes_prompt()`) as the ordinary claude session it was, same id and account. Restore then reopens a clean plain session the user can Start Team again; its run record is released as for any tab not reopened. Add a test that captures during an owed wait and gets kind ≠ team.

## Rule check TM (fix round 1 changes)
| Rule | Result | Evidence |
|---|---|---|
| BASE-16 | pass | `claude_screen::idle`, `restart::READ_GAP`, `restart::start_again` reused |
| BASE-20 | pass | removed branches replaced by `promote_failed`; `team.switch_busy` still used by team-tab switches |
| BASE-22 | pass | `in_place_wait`, `in_place_back`, `promote_busy` in the TM block, en + vi |
| BASE-35 | fail | USER-13: endless idle wait with no code-side end — re-check finding 1 |
| AC-T1 | pass | the mark redraws on the poll that flips it (monitor_tab.rs:553-557) |
| AC-T2 | fail | a restore while the prompt is owed gives a silent half-mode — re-check finding 2; every other path now has no half-mode or warns |
| USER-13 | fail | re-check finding 1 (a stuck promote is left to the user to notice) |
| USER-7 | pass | the owed prompt follows the limit switch and the D90 reset (test `a_limit_before_the_team_prompt_gives_it_to_the_next_accounts_team_run`) |
| USER-20 | pass | no cargo by the reviewer; one `cargo check` by the developer |
| D-WS2-5, D-WS2-6 | pass | unchanged behaviour; badge-first layout keeps the mark at the existing spot |

Project files written by this reviewer: none.

CHANGES TM — round 1: M1-M4 and the 3 minors fixed; 2 new major (open items 1 and 2, both judged in scope), 0 minor

## Re-check (fix round 2)

Scope: `git -C .claude/worktrees/ws2-tm show f08779c`. Read only, no cargo (USER-20). Files read: ai/switch.rs, ai/team_start.rs, ai/restore.rs, ai_switch_tests.rs (3 new tests + updated happy path), i18n en/vi, docs/team.md. Followed: `launch` callers (ai/mod.rs:1668, 1881).

- M5 (endless idle wait): fixed.
  - `IDLE_WAIT` is 120 s and `Phase::Idle.since` records when the wait began. When the time is up, `idle_point` drops the pending without touching the run, the hold or the team flag, and shows one `in_place_gave_up` warning that names the likely cause and the next step.
  - `starting_new` no longer counts a promote still in Idle. Start Team for another folder now goes ahead (test `a_promote_waiting_for_idle_does_not_block_a_team_of_another_folder`).
  - For the same folder, both `start` (`waits_here`) and `launch` (`promote_waits`, which the picker path also reaches) give the `in_place_waiting` notice and queue nothing. A second leader cannot start beside the waiting tab.
  - A limit or an exited run still hangs up at once (round 1).
  - Test `start_team_gives_up_after_the_idle_wait_when_a_draft_stays_in_the_input_box` covers 60 s, 119 s, 120 s, nothing typed, and Start Team usable again.
  - The developer chose not to hang up on a second Start Team. I accept that: my suggestion was optional, and the bound alone now ends the stuck state without cutting a turn or losing a draft.
- M6 (owed prompt across a vr-ide restart): fixed.
  - `State::owes_prompt()` is true when `State.owed` or a pending `owed` is set. While it is true, `restore::capture` saves the tab with `kind` "" and `run` "", keeping the id and account. The `team` name is dropped only when the promote gave it (`State.named`); a name the user gave stays.
  - Once the prompt has been typed, the tab is saved as a team tab.
  - The session.rs load normalisation stays consistent ("" kind clears run). `&String == &str` in the label filter type-checks.
  - Test `a_tab_that_still_owes_its_team_prompt_is_saved_as_the_plain_session_it_was` covers both cases: the team run waiting for its input box, and the D90 wait followed by the prompt at the reset.
- No new findings. The diff has no effect on non-promote switches: `owes_prompt` is false for them and `Idle` occurs only in a promote. The developer's compile check ran after all of this round's edits (check-r2.log, exit 0, 0 warnings).
- D-WS2-6: the user confirmed approach (a), restart in place with `--resume`. The implementation matches it.

## Rule check TM (final)
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | rounds touch only the promote, monitor mark, restore capture, i18n, docs, tests |
| BASE-16 | pass | claude_screen::idle, restart::READ_GAP/start_again, the existing wait-bound pattern reused |
| BASE-20 | pass | no key or field removed while still used |
| BASE-22 | pass | `in_place_gave_up`, `in_place_waiting` in the TM block, en + vi |
| BASE-32 | pass | D-WS2-5 kept; D-WS2-6 as (a), confirmed by the user |
| BASE-35 | pass | USER-13 and USER-7 hold (below) |
| BASE-47 | pass | Readers list (saved kind/run/label) matches my reading of session.rs/restore.rs |
| AC-T1 | pass | notice per toggle; mark follows `shows_on`, redraws on the poll that flips it; test in commands/team.rs |
| AC-T2 | pass | same tab, `--resume <id>`, prompt typed once at the idle box; every failure or give-up leaves a plain session with a notice; never saved as a team tab before the prompt |
| D-WS2-5 | pass | status bar right end, after the attention badge, no new row |
| D-WS2-6 | pass | `in_place` eligibility decided by code; otherwise today's flow |
| USER-13 | pass | idle point, the give-up bound, the owed prompt across limit/reset/restore all decided by code |
| USER-7 | pass | a promoted tab switches as a team tab; the owed prompt follows the switch / reset |
| USER-20 | pass | reviewer ran no cargo; developer one `cargo check` per round |

Project files written by this reviewer: none.

APPROVED TM — round 2: M5 and M6 fixed; 0 blocker, 0 major, 0 minor open
