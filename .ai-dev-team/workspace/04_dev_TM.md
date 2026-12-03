# TM Team monitor ON/OFF notice + indicator; Start Team activates in the focused plain claude session
Worktree: .claude/worktrees/ws2-tm (branch team/ws2-tm)

## Progress
- started: read brief, spec addendum D-WS2-5, D-WS2-6, AC-T1, AC-T2
- read: commands/team.rs, ai/monitor_tab.rs (toggle already posts switched_on/off info notices), ai/team_start.rs, ai/spawn.rs, ai/mod.rs start_run, ai/switch.rs, ui/status_bar.rs, ui/ai_view.rs
- finding: a team leader differs at spawn only (--mcp-config grant bound to the pid, AI_DEV_TEAM_NATIVE=1, leader --settings allow list, override system prompt, pinned run snapshot) -> a running claude cannot become one in place; AC-T2 fallback used: restart the same tab on the same account and conversation (--resume <id>) as a team run, then type /ai-dev-team:dev-team once at its idle input box (switch state machine reused)
- code: ai/switch.rs (Pending.team, to_team, promoted, watch/advance/tick branches), ai/team_start.rs (Then::Promote, in_place, starting_new/waits_for/need_of/check/finish), i18n en/vi (team.in_place*, orch_monitor.switched_on/off, indicator*)
- code: ai/monitor_tab.rs (Watch::shows_on, indicator), ui/status_bar.rs (render_monitor at the right end, before the attention badge, every focus)
- tests written: commands/team.rs (1 new + 2 assertion updates), ai_switch_tests.rs (3 new); docs/team.md, docs/commands.md updated
- next: rustfmt, one cargo check (USER-20)
- check: cargo check --workspace --all-targets: `Finished dev profile ... in 41.30s`, exit 0, 0 warnings (log .ai-dev-team/workspace/qa-artifacts/TM/check.log); target dir deleted
- self-review: failure notices of a promoted tab now say "AI: Start Team: <error>" instead of "switch to ... failed" (ai/switch.rs ensured/run Err branches), rustfmt'd

## Summary
- Files changed: crates/vr-ide/src/ai/switch.rs, crates/vr-ide/src/ai/team_start.rs, crates/vr-ide/src/ai/monitor_tab.rs, crates/vr-ide/src/ui/status_bar.rs, crates/vr-ide/src/commands/team.rs (tests), crates/vr-ide/src/ai_switch_tests.rs (tests), crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/vi.toml, docs/team.md, docs/commands.md
- Shared files touched (parallel tasks): none of W1/L1/P1's parts. ai/mod.rs, commands/terminal.rs and the paste paths are untouched; the shared spawn function (`spawn_kind_in`/`start_run`) is untouched — the team-start branch sits in `team_start::start` (the caller) and the restart reuses the switch machine.

### D-WS2-5 / AC-T1 — monitor notice and indicator
- The toggle already posted an info notice ("Monitor on: it scans while the team works" / "Monitor off"); it now reads `Team monitor: ON (it scans while the team works)` / `Team monitor: OFF` (i18n orch_monitor.switched_on/off, en+vi).
- Indicator: the status bar's right end shows ` Monitor ON ` (` MON ` below ~42 cells, nothing below 17) while the window's team repo has its monitor on, in every focus state (editor, AI panel, terminal), before the attention badge; it reflows the rest of the bar. Source: `monitor_tab::indicator` reading `Watch::shows_on(repo)` (memory only, per frame); the watch is refreshed by the toggle at once and by the existing poll (every POLL while a team runtime exists), so it shows again after a restart at the first poll. No new row.

### D-WS2-6 / AC-T2 — Start Team in the focused plain claude session
- Finding (AC-T2 fallback clause): a vr-ide team leader differs from a plain claude run only at process start — `--mcp-config` with a leader token bound to the child pid, `AI_DEV_TEAM_NATIVE=1`, the leader `--settings` allow list (no workspace grant), the overrides system prompt, the run-pinned `--plugin-dir`, `team_run` usage flag (ai/mod.rs start_run). A running claude cannot get these, so "in place" without a restart would be a silent half-mode (a prose leader with the plugin but none of the team tools).
- How vr-ide gets the same result (the spec's own example): Start Team with the panel focused on an eligible plain claude tab hangs up that run (killed after 5 s like a switch), marks the tab a team tab once the run has ended, checks the team's copy as for a new team run (`Then::Promote`, migration + runtime reprobe as for a new run), and starts the SAME tab on the SAME account and conversation (`--resume <id>`) as a team run; at its idle input box it types `/ai-dev-team:dev-team` + Enter once (the switch machine's continue-prompt step, with TEAM_PROMPT instead of the continue prompt). No new tab; the tab is named `team` unless the user named it; the run report starts (`record_run`); `s.team` persists, so restart / account switch / session restore keep it a team tab.
- Without a known conversation id: a new team conversation starts in the same tab with the prompt as its argv (as any team start), with a notice. Prompt not typable (dialog, login screen, user typed first, 30 s without the input box, a limit hit meanwhile): a warning tells the user to type `/ai-dev-team:dev-team` — no silent half-mode. Old run does not end: warning, the tab stays a plain session.
- Eligibility (decided by code, USER-13): AI panel has the focus (palette over it counts), active session is local `claude`, not a team tab, no switch under way, its folder is one of the workspace's local roots, no running team tab of that folder in this window (user's "if there is no team yet"), `/team @x` names none or the session's own account. Otherwise today's flow (new team tab / picker). A second Start Team while promoting → "the team is already starting".
- User-visible change vs "in place": the claude process restarts in the same tab (a brief redraw, conversation resumed). This is the spec's named fallback, so not reported BLOCKED; the leader may still prefer options: (a) this restart-with-resume (implemented), (b) type the prompt into the running session as a prose leader without team tools (rejected: half-mode), (c) keep opening a new tab (today).

- Deviations: added the "no running team tab of that folder" condition (not in D-WS2-6's list) from the user's words "(if there is no team yet)"; without it a second leader would start next to a running one.
- Out-of-scope noticed: none.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| ON/OFF notice | ai/monitor_tab.rs toggle, i18n [orch_monitor] | reused the existing notice path; changed text only |
| monitor state per frame | monitor_tab::Watch (poll/refresh) | reused; added `shows_on` |
| status bar spot | ui/status_bar.rs render (attention badge at the right end) | same right-end slot, drawn before the badge |
| restart a running tab on the same conversation | ai/switch.rs (hang-up/kill, copy check, resume by id, prompt at idle box) | reused the switch machine with a `team` flag (`to_team`) |
| team copy check / run record / migration | team_start::check / finish | reused with `Then::Promote` |
| team prompt text | spawn::TEAM_PROMPT | reused |
| capabilities.md | not changed: no new reusable component (to_team is specific) | — |

## Tests for the gate (written, not run — USER-20 batch mode)
- commands/team.rs `team_monitor_toggle_says_on_and_off_and_the_status_mark_follows_it_across_a_restart` — ON/OFF notice once per toggle (2 rounds), indicator Some/None, short form and no-room cut, status bar last row ends with "Monitor ON", gone after OFF, reappears after a fresh Watch + first poll (restart), shown with the AI panel focused too (AC-T1, D-WS2-5).
- commands/team.rs `team_monitor_toggle_flips_the_switch_in_the_orchestrating_window_and_it_persists` — assertions updated to `Team monitor: ON/OFF`.
- ai_switch_tests.rs `start_team_makes_the_focused_plain_claude_tab_the_leader_on_its_own_conversation` — no picker, notice, second start says already starting, same tab/serial/account/hold, argv `--plugin-dir … --resume <id>` without the prompt, team flag, label team@work, session capture kind "team", prompt typed once at the input box, log = start, start, prompt (AC-T2).
- ai_switch_tests.rs `start_team_in_a_plain_tab_without_an_id_starts_a_new_team_conversation_in_place` — prompt in argv after `--`, no resume/continue, one tab, notice, nothing typed.
- ai_switch_tests.rs `start_team_keeps_the_new_tab_flow_when_the_focused_tab_cannot_become_the_leader` — `@other account`, panel unfocused, non-claude tool → today's flow (D-WS2-6 "otherwise").
- Related set for the gate: `cargo test -p vr-ide --lib -- team switch monitor_tab orch_monitor status_bar ai_team place_audit i18n` (team_start/switch/monitor changes; i18n key parity; place audit untouched but nearby).

unverified: the two failure-message branches edited in ai/switch.rs after the single allowed cargo check (same call shapes as existing `app.tf("team.start_failed", &[("error", &e)])` lines); the batch gate compiles them.

## Self-review (COST-31)
- Borrow/flow: promote failure paths drop the pending (hold kept until the run ended; on a failed start both holds go as for any switch, Enter restarts as team). Limit hit during the prompt wait → warning (tick). Login/dialog → warning, no account hopping for a promote. No new key, no setting.
- Snapshots: unaffected (indicator only when the monitor is on; default off).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to team start, switch machine, monitor indicator, i18n, docs, tests (git diff --stat: 10 files) |
| BASE-3 | n-a | USER-20 batch mode: tests written, not run; red/green at the batch gate (listed under Tests for the gate) |
| BASE-4 | pass | cargo check output above (exit 0, 0 warnings); tests run at the gate per USER-20 |
| BASE-5 | pass | the check ran through run-heavy.sh; nothing left running |
| BASE-6 | pass | English code/comments/notes; comments say why, no bug history |
| BASE-10 | pass | only one compile check (USER-20); related set listed for the gate |
| BASE-11 | pass | no stash/checkout/reset; worked only in .claude/worktrees/ws2-tm |
| BASE-14 | pass | the check ran as a background task; turn ended until notified |
| BASE-15 | pass | no process stopped; the background check ended by itself |
| BASE-16 | pass | Reuse table: switch machine, Watch, notice path, status bar slot reused |
| BASE-19 | pass | notes created first, progress lines per step |
| BASE-22 | pass | new i18n keys follow [team]/[orch_monitor] naming (in_place*, indicator*) |
| BASE-23 | pass | both entry paths share `team_start::start` (palette `ai.start_team` and `/team`); tests call start() and the monitor command via run_command |
| BASE-24 | pass | no git add/commit |
| BASE-25 | n-a | guard run belongs to the batch gate (USER-20 forbids test/clippy runs here) |
| BASE-32 | pass | D-WS2-5 (notice + right-end status mark, no new row), D-WS2-6 (in place, else new tab) kept; one extra eligibility condition documented under Deviations |
| BASE-35 | pass | USER-4/5/13/20 rows below |
| BASE-38 | pass | rustfmt run only on the 6 changed .rs files |
| BASE-45 | pass | AC-T1/AC-T2 texts read from 01_spec-ws2.md addendum |
| BASE-51 | pass | no experiment/mutation on project files (copies taken only as backups, removed) |
| BASE-54 | pass | target dir in $TEAM_WS/qa-artifacts/TM/target, deleted before hand-back |
| BASE-55 | n-a | TUI app; flows proven by the app's own integration tests (ai_switch_tests real PTY scripts), no web e2e suite |
n-a: BASE-2 (no API contract) · BASE-7 (no commit) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-9 (no new input boundary; account arg validated by the existing path) · BASE-12 (no other repository) · BASE-13 (no untracked file deleted) · BASE-18 (no sub-agents) · BASE-20 (nothing removed; changed i18n values keep their keys) · BASE-21 (no secrets in output) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data written) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no browser/outward write/credentials) · BASE-31 (no containers) · BASE-33 (no other system) · BASE-34 (no blocked step) · BASE-36 (single app) · BASE-37 (feature request, not a runtime defect repro) · BASE-39 (no schema) · BASE-42 (no test settings) · BASE-43 (no access rule) · BASE-44 (no fake adapter) · BASE-46, BASE-48 (no runtime evidence claimed) · BASE-47 (no computed value fixed) · BASE-49 (no installed program's usage learned) · BASE-50 (developer, not verifier) · BASE-52 (no request closure) · BASE-53 (the monitor switch has no reset/expiry)
| COST-1 | pass | the one heavy command via run-heavy.sh |
| COST-3 | pass | no sleep loops; background task + notification |
| COST-8 | pass | batched reads/edits after the watchdog note; edits per file in few passes |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set for the gate includes tests naming the changed modules (team, switch, monitor_tab, status_bar) |
| COST-13 | pass | scratch only in $TEAM_WS/qa-artifacts/TM |
| COST-16 | pass | check output to qa-artifacts/TM/check.log, trimmed here |
| COST-26 | pass | no test run (batch); related set named for the gate |
| COST-31 | pass | Self-review section above (fixed: promote failure notices) |
| COST-37 | pass | compiler command through run-heavy.sh with the brief's CARGO_TARGET_DIR |
| COST-38 | pass | batch mode: one `cargo check`, tests listed under Tests for the gate |
| COST-39 | pass | run-heavy.sh reported no leftover processes |
n-a: COST-2, COST-6, COST-19, COST-20, COST-21, COST-24 (qc/test-run roles) · COST-4, COST-11, COST-18, COST-28 (no suite/e2e run) · COST-5, COST-7 (no browser/server) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14 (no CI wait) · COST-15, COST-17 (no snapshot regenerated) · COST-23 (no long verification run) · COST-25 (no load generator) · COST-30 (reviewer rule)
| USER-20 "batch mode: write code and tests WITHOUT running cargo build/test/clippy" | pass | no cargo build/test/clippy; exactly one `cargo check --workspace --all-targets` in background via run-heavy.sh with the given target dir; rustfmt on own files; target deleted |
| USER-13 "vr-ide code is the primary decision maker" | pass | eligibility, restart, id/new-conversation choice, prompt typing and fallbacks all decided in code (team_start::in_place, switch::to_team/watch); nothing asked of the model or user |
| USER-5 "vr-ide's own window is the reference for keys; one key per command; never add a fallback key" | pass | no key added or changed; commands stay palette / `/team` |
| USER-4 "never change other applications or system settings to make a feature work" | pass | no other application or system setting changed; claude is only restarted with its own flags |
| USER-7 "when a Claude/Codex session hits a usage limit, vr-ide switches it to the next account with room" | pass | a limit before the team prompt carries it to the next account (round 1 test a_limit_before_the_team_prompt_…) or to the own reset (round 2 test a_tab_that_still_owes_…) |
- Decision D-WS2-5 kept: notice text `Team monitor: ON/OFF` (i18n en/vi), indicator at the status bar's existing right-end slot (ui/status_bar.rs render_monitor), no new row |
- Decision D-WS2-6 kept: team_start::start → in_place → switch::to_team; other cases fall through to today's flow (test start_team_keeps_the_new_tab_flow_…) |
| AC-T1 | pass | test team_monitor_toggle_says_on_and_off_and_the_status_mark_follows_it_across_a_restart (at the gate) |
| AC-T2 | pass | tests start_team_makes_the_focused_plain_claude_tab_the_leader_… and …_without_an_id_… (at the gate); fallback route documented above |

nothing left running.

DONE TM

## Fix round 1
### Progress
- read: review_TM.md (M1-M4, 3 minors), git show 3524dc3, ai/restart.rs, claude_screen::idle, switch.rs (tick/move_on/wait_over/to_team/advance/start/ensured/run/watch/next_after_login), team_start.rs start/check/finish, ai_switch_tests harness, team_native_tests harness, status_bar render, monitor_tab poll
- code: switch.rs (Phase::Idle + idle_point/hang_up_promoted, promote_failed, State.owed/Pending.owed carried through tick/move_on/wait_over/next_after_login, watch unified on `owed`, s.team set in promoted()), team_start.rs (plugin source checked before to_team, no_source()), restart.rs (start_again pub(crate)), status_bar.rs (badge first), monitor_tab.rs (poll redraws on mark change), i18n en/vi (in_place_wait, in_place_back, promote_busy), docs/team.md
- tests written: ai_switch_tests.rs (8 new + 2 updated), team_native_tests.rs (1 new), commands/team.rs (poll assert + badge/mark layout)
- next: rustfmt (done), one cargo check (USER-20)
- check: `cargo check --workspace --all-targets` via run-heavy.sh (target in qa-artifacts/TM/target): `Finished dev profile [unoptimized] target(s) in 40.40s`, exit 0, 0 warnings (log qa-artifacts/TM/check-r1.log); target dir deleted

### Findings
- M1 fixed. Preconditions that can fail synchronously (the plugin source) are checked in `team_start::start` before `to_team` touches the run (Err, nothing touched). `s.team` is no longer set when the old run ends: start/ensured use `s.team || p.team` for the check and kind, and only `promoted()` marks the tab a team tab once the team run is in it. Every promote failure after the run ended (copy check incl. last busy answer, `start_program`) goes through `switch::promote_failed`: pending dropped, `team = false`, `run = None`, the session's own hold kept, Start Team's notice + `team.in_place_back`, and the ordinary run is restarted on its conversation through `restart::start_again` (code decides, USER-13). So no team tab ever exists without its prompt, and the session file never records one. The `team.in_place` notice is posted by `to_team` before anything the start may say (ordering fixed).
- M2 fixed. New `Phase::Idle { read_at }`: `to_team` hangs up at once only when the run is exited, at a limit, or `claude_screen::idle` holds; otherwise the promote waits (notice `team.in_place_wait`) and `advance → idle_point` reads the screen every `restart::READ_GAP` and hangs up at the first idle point (same rule and gap as ai/restart.rs, BASE-16). A limit ends the turn, so `limit_seen` lets the promote go on at once (`ending()` covers Idle, so the limit event is not acted on in between; the team run then meets the limit and M3 carries the prompt).
- M3 fixed. `Pending.owed` (the new run gets TEAM_PROMPT in place of the continue prompt) is set by `promoted()`; when a limit takes the watched start over, `tick` moves it to `State.owed`, and `move_on` / `wait_over` (D90 own-account reset, `here`) take it into the new Pending; `next_after_login` keeps the same Pending. `watch` picks TEAM_PROMPT over `ai_auto_switch_prompt` whenever `owed`. Every path that drops an owed prompt without typing says so (`team.in_place_type`): no switch and no wait after the limit (`owed_left`), the wait ended by input/another run, the run exited, PROMPT_WAIT, dialog, typed first, write error, login with no account left / cap reached.
- M4 fixed: tests below, each red on 3524dc3 (reason per test).
- Minor status_bar fixed: the attention badge is computed first on the full width; the monitor mark gets only what the badge leaves (`[bar][mark][badge]`).
- Minor monitor_tab fixed: `poll` returns true when `shows_on(repo)` changed during that poll.
- Minor busy text fixed: a promote's last busy answer says `team.promote_busy` ("AI: Start Team failed: …"), not the switch text.

### New states (round 1)
- `Phase::Idle` (promote waits for the idle point). Quit: memory only; the tab is restored as the plain session it is. Close tab: pending goes with the session. Second Start Team: "already starting" (`promoting()`). Manual account switch / planned roots restart: refused / skipped while busy (existing guards). Limit meanwhile: hang-up at once (test via M3 path). Run exits by itself: the promote goes on and starts the team run. Never idle (a background pill that stays): the promote keeps waiting after its notice; no data at risk (nothing is hung up), no new key added (USER-5).
- `State.owed`: memory only. Quit while a prompt is owed (seconds before the prompt, or during a D90 wait after a limit mid-promote): the restored team tab resumes without typing it and without a notice. Not fixed here (the session file schema is not this task's); open item for the leader.
- Failure restart (`promote_failed → restart::start_again`): its own copy check can fail too; then the existing restart error shows and the tab stays an exited plain tab (Enter restarts it). No data loss: the conversation id is kept.

### Tests for the gate (round 1; written, not run — USER-20)
- ai_switch_tests.rs `start_team_waits_for_the_idle_point_before_it_ends_the_plain_run` (M2): output just seen → `waits_for_idle`, wait notice once, 0.9 s on: same pid, running, log = 1 start; quiet at the box → hung up, team run. Red on 3524dc3: no `waits_for_idle`/`in_place_wait`, hang-up at once.
- `start_team_without_a_plugin_source_leaves_the_plain_session_untouched` (M1): Err "not available here", no leader notice, same pid, not team, log 1 start. Red: 3524dc3 hung up first, the check failed after.
- `a_failed_team_check_leaves_an_ordinary_session_that_goes_on_on_its_conversation` (M1, M4 check failure, busy minor): two busy answers → `team.promote_busy` once, no "AI: switch to", `in_place_back`, `!team`, `run None`, hold kept, capture kind ≠ team; after unlock the ordinary run restarts with `--resume|ID|`, no TEAM_PROMPT, log 2 starts. Red: 3524dc3 left `team = true`, said `team.switch_busy`, no restart.
- `a_plain_run_that_outlives_the_kill_stays_an_ordinary_session` (M4 not ended): fake tab after the hang-up; given up after 5 s + 2 s with `team.in_place_not_ended` once; `!team`, hold kept, no check/start for 60 s.
- `start_team_types_no_prompt_after_the_user_typed_and_says_so` (M4 typed first): `in_place_type` once, no TEAM_PROMPT in the log, tab is a team tab.
- `start_team_types_no_prompt_under_a_dialog_and_says_so` (M4 dialog): trust dialog on the team run only → `in_place_type` once, nothing typed, no other account tried.
- `a_limit_before_the_team_prompt_gives_it_to_the_next_accounts_team_run` (M3, M4 limit, "a later switch keeps it one"): limit on the team run before the prompt → switch to personal with `--plugin-dir … --resume ID`, still team, log ends `got personal /ai-dev-team:dev-team`, no continue prompt, no "was not typed" notice. Red: 3524dc3 warned and typed the continue prompt.
- `start_team_keeps_the_new_tab_flow_while_a_team_tab_of_the_folder_runs` (M4 condition): plain tab untouched, team picker opens.
- Updated: the happy path and no-id tests call `idle_now(i)` before Start Team; the happy-path doc points to the limit test for "a later switch keeps it one".
- ai/team_native_tests.rs `team_start_in_a_plain_tab_binds_a_new_leader_grant_to_its_team_run` (M4 grant): one tab, team, new pid, `grant.bound`, `assert_native` on the new start, `--resume ID`, no prompt in argv, one config.
- commands/team.rs `team_monitor_toggle_says_on_and_off_…`: first poll after the restart returns true (red on 3524dc3: false with the view hidden); with an attention session the badge shows and MON does not at (badge minimum + 2) cells (red on 3524dc3: mark took the cells, badge gone); at 80 both, mark left of the badge.
- Related set for the gate: `cargo test -p vr-ide --lib -- team switch monitor_tab orch_monitor status_bar ai_team team_native restart claude_screen i18n`.

### Reuse (round 1)
| Needed | Looked in | Result |
|---|---|---|
| wait for claude's idle point before a restart | ai/restart.rs, claude_screen::idle | reused `claude_screen::idle` and `restart::READ_GAP` (same rule as the planned restart) |
| restart the plain run after a failed promote | ai/restart.rs `start_again` (Enter's path incl. its copy check) | reused, made `pub(crate)` |
| plugin source precondition text | team_start::check | factored into `no_source()`, used by both |
| fake tab that outlives the kill | ai_switch_tests `a_run_that_outlives_the_kill_is_not_switched` | same `TermTab::fake` technique |

### Self-review (round 1)
- Borrows checked by the compile (exit 0, 0 warnings). Non-team paths kept byte-for-byte in behaviour: watch's Dialog/Ready branches reduce to the old ones when `owed` is false; ensured/run non-team Err arms unchanged.
- Mixed clocks: `team_start::start` passes `Instant::now()`; tests that need an exact not-quiet window call `switch::to_team(.., e.t)` directly.

### Rule compliance (round 1: rows this round exercised; all other IDs as in the table above)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the findings' code: switch.rs, team_start.rs, restart.rs (visibility), status_bar.rs, monitor_tab.rs, i18n, docs/team.md, tests; no ai.new/picker, handle_mouse, commands/terminal.rs or paste code touched |
| BASE-3 | n-a | USER-20 batch mode: tests written, red reasons per test listed above; run at the gate |
| BASE-4 | pass | cargo check exit 0, 0 warnings (qa-artifacts/TM/check-r1.log) |
| BASE-6 | pass | English comments saying why; no bug history |
| BASE-10 | pass | one compile check only; related set listed for the gate |
| BASE-14 | pass | the check ran as a background task; turn ended until notified |
| BASE-16 | pass | Reuse table (round 1): claude_screen::idle + READ_GAP, restart::start_again, fake-tab technique |
| BASE-19 | pass | Fix round 1 progress lines above |
| BASE-20 | pass | removed nothing still referenced: the inline busy/start_failed branches replaced by promote_failed; `team.switch_busy` still used by team-tab switches |
| BASE-22 | pass | new keys in the `[team]` TM block next to `in_place*` (in_place_wait, in_place_back, promote_busy), en + vi |
| BASE-23 | pass | palette and `/team` both go through `team_start::start` → precondition → `to_team`; tests drive `start()` and `to_team()` |
| BASE-24 | pass | no git add/commit |
| BASE-32 | pass | D-WS2-6 restart-with-resume kept (leader's recommendation, swappable: all promote logic sits behind `to_team` / `Pending.team` / `promote_failed`); AC-T2 no-half-mode now holds on every failure path |
| BASE-35 | pass | USER-4/5/7/13/20 rows below |
| BASE-38 | pass | `rustfmt --edition 2024` on the 8 changed .rs files only |
| BASE-51 | pass | no experiment on project files; the watch rewrite was a planned edit (backup copy removed) |
| BASE-54 | pass | target dir in qa-artifacts/TM/target, deleted |
| COST-1 | pass | the compile through run-heavy.sh |
| COST-3 | pass | no sleep loops; background task + notification |
| COST-8 | pass | grouped edits per file; perl for multi-line replacements, Edit tool otherwise |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set includes team_native, restart, claude_screen (files the change names) |
| COST-31 | pass | Self-review (round 1) above |
| COST-37 | pass | compiler run with the brief's CARGO_TARGET_DIR |
| COST-38 | pass | batch mode: one cargo check, tests under Tests for the gate |
| COST-39 | pass | run-heavy.sh reported no leftover processes |
| USER-20 | pass | no cargo build/test/clippy; one background `cargo check --workspace --all-targets` (first run passed, no second); rustfmt on own files; target deleted |
| USER-13 | pass | code decides when to hang up (idle point / limit), restores the plain session and restarts it on failure, carries the owed prompt through a limit switch or reset, and tells the user whenever it cannot type it |
| USER-7 | pass | a limit mid-promote switches accounts and the team prompt is typed on the next account's run without the user (test a_limit_before_the_team_prompt_…) |
| USER-5 | pass | no key added or changed; no cancel key for the idle wait |
| USER-4 | pass | no other application or system setting changed |
| AC-T2 | pass | written tests above (gate); every failure branch leaves either the plain session or a team tab whose prompt was typed or announced |
n-a (round 1): the remaining BASE-*/COST-* IDs keep their status and reasons from the round-0 table above (no commit, dependency, schema, browser, credential, container or other-repo work this round).

nothing left running.

DONE TM

## Fix round 2
### Progress
- read: review_TM.md `## Re-check (fix round 1)` (M5, M6), git show c3908d5, switch.rs (State, Phase::Idle, to_team, idle_point, advance, promoted), team_start.rs (start, in_place, starting_new, launch), restore.rs capture, claude_screen::idle, ai_switch_tests harness (AGENT script, open_plain_focused, idle_now, limit_until, seed_limit), i18n [team] TM block, docs/team.md
- code: switch.rs (IDLE_WAIT, Phase::Idle.since, idle_point -> IdleWait with give-up notice, waits_for_idle non-test, owes_prompt, State.named set in promoted), team_start.rs (starting_new skips idle waits, waits_here/promote_waits/waiting_text in start and launch), restore.rs capture (owed -> plain kind/run, promote-given name dropped), i18n en/vi (in_place_gave_up, in_place_waiting), docs/team.md
- tests written: ai_switch_tests.rs (AGENT draft command, 3 new tests, happy path capture assertion moved after the prompt)
- next: rustfmt (done on the 4 changed .rs files), one cargo check (USER-20)
- check: `cargo check --workspace --all-targets` via run-heavy.sh (target in qa-artifacts/TM/target): `Finished dev profile [unoptimized] target(s) in 41.38s`, `exit 0`, 0 warnings (log qa-artifacts/TM/check-r2.log); target dir deleted

### Findings
- M5 fixed. `switch::IDLE_WAIT` (120 s). `Phase::Idle` now records `since`; `idle_point` returns `IdleWait::{Over, Waiting, GaveUp}`: while the plain run is running and has met no limit, a due read at the idle point still hangs up as before; otherwise, once `IDLE_WAIT` has passed since the promote began, the promote is dropped (`pending = None`, nothing hung up, typed or started; `team`, `run`, hold untouched) with one warning `team.in_place_gave_up` ("{who} did not become idle within 2 minutes (a draft in its input box, or a task still running?); it stays an ordinary session. Start Team again once it is idle"). `advance` returns true on GaveUp (redraw). A second Start Team: `starting_new` no longer counts a promote in `Phase::Idle` (the later phases last seconds and still say "already starting"); `team_start::start` asks `waits_here` (panel focused on a plain claude tab whose folder has a promote waiting) and `launch` asks `promote_waits(root)`: same folder → info `team.in_place_waiting` ("{who} becomes the team leader once it is idle (it waits up to 2 minutes); nothing else was started"), nothing queued; another folder → today's flow. Reviewer's alternative "hang up now" not taken: it would cut the turn short or throw away the draft the wait exists to protect. Minutes in both texts come from `IDLE_WAIT` (no drift).
- M6 fixed. `State::owes_prompt()` = `State.owed` or a pending with `owed`. `restore::capture`: such a tab is saved with `kind` "" and `run` "" (same `session_id` and `account`), and without the team tab name the promote gave it (`State.named`, set in `promoted()` only when the user had not named the tab; a name the user gave stays). Restore reopens it as the plain session it was (`--resume <id>`), ready for Start Team again; once the prompt is typed it is saved as a team tab.

### Readers (BASE-47: saved `kind` / `run` / `label` now computed with `owes_prompt`)
- session.rs:1488 load normalisation (a non-team kind is cleared, an empty kind clears `run`): consistent with "" / "".
- restore.rs `is_team` → reopen as a team tab or as an ordinary one; `team_start::need_of` `Then::Restore` reads `saved.run` only for team kind.
- restore reopen sets the tab name from `label` ("" → the default `claude@work` label).
- Live readers of `s.team` / `s.name` (status bar, label, switch, restart) are unchanged: only the saved copy differs while the prompt is owed.

### New states (round 2)
- Give-up timer (`Phase::Idle.since`). Quit: memory only; the tab is plain (`team` false) and restored plain. Close the tab: the pending goes with it. Cancel/Esc: no key (USER-5); the bound ends it. Error halfway: nothing was touched before the hang-up. Input changes: the draft cleared → the next read (every `restart::READ_GAP`) finds the idle point and the promote goes on; a new turn sent → it is waited for, within the same bound. Second request: same folder → waiting notice; another folder → starts (test). Limit meanwhile → hang-up at once (round 1). Run exits by itself → promote goes on (round 1). Never idle (a background pill) → given up after 2 min with the notice (test with a draft).
- `State.named`: set once in `promoted()`; read only while `owes_prompt()`; a rename by the user during that window is kept (compared with the team tab name).
- `owes_prompt` in capture: the prompt typed → team; the prompt dropped with its notice (typed first, dialog, 30 s) → saved as team, as round 1 accepted (announced, not silent).

### Tests for the gate (round 2; written, not run — USER-20)
- ai_switch_tests.rs AGENT: new `draft` command (an input box with text left in it).
- `start_team_gives_up_after_the_idle_wait_when_a_draft_stays_in_the_input_box` (M5): draft → `waits_for_idle`, `starting_new` false; at 60 s a second Start Team gives exactly the `in_place_waiting` notice, still waiting; at 119 s still waiting; at 120 s dropped: not busy, not team, same pid, hold kept, `in_place_gave_up` once; 60 s on: no copy check, log = start, got draft (nothing typed or started), capture kind ≠ team; Start Team again → waits again, no "already starting". Red on c3908d5: no give-up (waits forever) and the second Start Team said "already starting".
- `a_promote_waiting_for_idle_does_not_block_a_team_of_another_folder` (M5): while the draft tab waits, `launch` for its folder → `in_place_waiting` only, nothing queued; `launch` for another folder → queued (`starting_new`), its team tab opens in that folder, 2 sessions, the plain tab still waits and is not team. Red on c3908d5: both launches said "already starting".
- `a_tab_that_still_owes_its_team_prompt_is_saved_as_the_plain_session_it_was` (M6, USER-7): team run waiting for its box → capture kind "", label "", run "", id ID, account work; limit with every other account limited → D90 wait on its own reset, still owed, same capture; at the reset the team prompt is typed into the live team run → capture kind "team", label "team", run set; log = start, start, got bare, got `/ai-dev-team:dev-team`. Red on c3908d5: capture said kind "team" while owed.
- Updated `start_team_makes_the_focused_plain_claude_tab_the_leader_on_its_own_conversation`: capture kind ≠ team before the prompt, "team" after it.
- Related set for the gate: `cargo test -p vr-ide --lib -- team switch restore session ai_account ai_team team_native remote_ai claude_screen i18n` (files naming restore::capture / starting_new / launch / waits_for_idle: ai_switch_tests, ai_team_tests, ai_account_tests, session_view_tests, ai_tests, remote_ai_tests, team_native_tests, session.rs).

### Reuse (round 2)
| Needed | Looked in | Result |
|---|---|---|
| bound on a wait with a notice | restart.rs (RESTART_NOTICE), switch.rs END_WAIT/PROMPT_WAIT | same pattern: a `Duration` const + `since` on the phase |
| screen read cadence | restart::READ_GAP | reused unchanged |
| "is it waiting" query | switch::State::waits_for_idle (test-only) | made non-test and reused by team_start |
| fake draft screen | ai_switch_tests AGENT script commands | added one `draft` command next to `relogin` |
| capabilities.md | not changed: nothing reusable outside TM | — |

### Self-review (round 2)
- Compile: exit 0, 0 warnings, after the last edit (rustfmt before the check). Borrows in `idle_point` follow the round-1 shape (`read_at`/`since` dead before `claude_screen::idle(s, ..)`).
- Non-promote switches unaffected: `IdleWait::Over` for every phase but `Idle`; `starting_new` unchanged for `Then::New`/`Then::Promote` and for promotes past their idle point.
- Clocks: tests that need exact bounds call `switch::to_team(.., e.t)`; `team_start::start` (real clock) only where no bound is measured.

### Rule compliance (round 2: rows this round exercised; all other IDs keep the status and reason of the tables above)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only M5/M6 code: switch.rs, team_start.rs (start/launch/starting_new), restore.rs capture, i18n en/vi, docs/team.md, ai_switch_tests.rs; no ai.new/picker, handle_mouse, paste or cleanup code |
| BASE-3 | n-a | USER-20 batch mode: tests written with their red reason on c3908d5 (above); run at the gate |
| BASE-4 | pass | cargo check exit 0, 0 warnings (qa-artifacts/TM/check-r2.log) |
| BASE-6 | pass | English comments saying why; no bug history |
| BASE-10 | pass | one compile check; related set listed for the gate |
| BASE-14 | pass | the check ran as a background task; turn ended until notified |
| BASE-16 | pass | Reuse (round 2): READ_GAP, waits_for_idle, AGENT script, bounded-wait pattern |
| BASE-19 | pass | Fix round 2 progress lines |
| BASE-20 | pass | nothing removed; `#[cfg(test)]` dropped from `waits_for_idle` (now used by team_start) |
| BASE-22 | pass | `in_place_gave_up`, `in_place_waiting` in the TM `[team]` block next to `in_place*`, en + vi, same placeholders |
| BASE-23 | pass | both entry paths (palette `ai.start_team`, `/team`) go through `team_start::start` → `waits_here`; the picker/new-tab path through `launch` → `promote_waits`; tests drive `start()` and `launch()` |
| BASE-24 | pass | no git add/commit |
| BASE-32 | pass | D-WS2-6 restart-with-resume kept; AC-T2 no half-mode now also across a vr-ide restart |
| BASE-35 | pass | USER-4/5/7/13/20 rows below |
| BASE-38 | pass | `rustfmt --edition 2024` on the 4 changed .rs files only |
| BASE-47 | pass | `### Readers` above lists every reader of the saved kind/run/label |
| BASE-51 | pass | no experiment on project files |
| BASE-54 | pass | target dir in qa-artifacts/TM/target, deleted |
| COST-1 | pass | the compile through run-heavy.sh |
| COST-3 | pass | no sleep loops; background task + notification |
| COST-8 | pass | edits grouped per file; perl for the i18n inserts |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set includes the test files naming restore::capture / starting_new / launch / waits_for_idle |
| COST-31 | pass | Self-review (round 2) above |
| COST-37 | pass | compiler run with the brief's CARGO_TARGET_DIR |
| COST-38 | pass | batch mode: one cargo check, tests under Tests for the gate (round 2) |
| COST-39 | pass | run-heavy.sh reported no leftover processes |
| USER-20 | pass | no cargo build/test/clippy; one background `cargo check --workspace --all-targets` (passed first time); rustfmt on own files; target deleted |
| USER-13 | pass | code ends the idle wait (IDLE_WAIT) and tells the user; code decides which Start Team waits (same folder) and which goes on; code saves an owed tab as plain |
| USER-5 | pass | no key added; the second Start Team is the same command |
| USER-7 | pass | the owed team prompt goes on at the own-account reset (test a_tab_that_still_owes_…) |
| USER-4 | pass | no other application or system setting changed |
| AC-T2 | pass | gate tests above: a stuck promote ends with a notice and the plain session untouched; a restore while owed reopens the plain session |
n-a (round 2): AC-T1 (status mark untouched this round) · BASE-53 (no new stored outside value; the reset wait is round 1's) · the remaining BASE-*/COST-* IDs as in the round-0 table.

nothing left running.

DONE TM
