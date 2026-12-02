# Review AW-4 — CHANGES_REQUESTED (6 major, 2 minor)

Scope: `git diff efb938b~1 efb938b` in .claude/worktrees/aw4, read only (batch mode). runtime: pending gate.

## Findings

[major] away_team.rs:241 `typed_line` — a typed `/hangs-up` switches away on at once and kills the plugin's own hand-off round (D187)
Scenario: the user is at the machine and types `/hangs-up`. `away::set(true)` runs before claude gets the line. The guard puts the session in `handoff` and says "AskUserQuestion is still allowed". vr-ide then fights it. The PTY fallback presses Esc on the AskUserQuestion widget the user is about to answer and types NUDGE; for a session started while away, the hook denies the call. The one round the user stayed for never reaches them.
Fix (leader decision): a typed `/hangs-up` marks the tab told and makes away "pending" for that serial. Away goes on when that session is idle again after the hand-off turn (or when auto away fires). Test: AskUserQuestion widget on screen after a typed `/hangs-up` → no Esc.

[major] away_team.rs:184 `tick` — when vr-ide types the command, the plugin's hang-up mode depends on the model (CLAUDE.md)
Scenario: auto away → vr-ide types hangs-up → the skill asks questions → vr-ide denies them (hook, or Esc + NUDGE, which ends the turn). The guard turns `active` only if a final message opens with `✅`, and the skill forbids `✅` "while anything still blocks". A `⏳` turn leaves the session in `handoff` for the rest of the period. Then the plugin's permission answers, outward-step refusals and idle-turn block never start. vr-ide's own enforcement still holds.
Fix: a deterministic path agreed with the plugin, for example `/ai-dev-team:hangs-up away`, which the guard turns straight into `active`. Until then, write in D187 and docs that the result depends on the model.

[major] mod.rs:1328 / away_team.rs:163 — the command goes to every local claude session, not only team sessions
Scenario: every local claude start gets `Kind::Plugin` (team_start.rs:129). Auto away is on by default after 10 min. So every idle ordinary chat tab gets a hand-off turn on each break and an iam-back "return summary" turn on return. That spends tokens, adds turns to unrelated conversations, and can write decisions.md. D187 says "(a vr-ide team session: --plugin-dir snapshot)".
Fix (leader decision): set the flag from `Kind::Team` only, or from sessions whose leader runs dev-team. Add a test.

[major] away_team.rs:174 `ready` — the user's first key on return gets mixed into iam-back, and the plugin stays hung up
Scenario: auto away is on and the tab is told. The user presses `h` in it. `user_input` turns away off, and the same loop pass finds `idle()` true because claude has not drawn `h` yet. claude receives `h/ai-dev-team:iam-back⏎`, which is a prompt, not the command: `HANGUP_OFF` does not match. The guard stays `active` while the user is present, and the book says not told, so nothing retries. The same happens when the user types right after a manual `ai.away`.
Fix: in `ready`, require `auto_clear.typed_at(serial)` to be older than `auto_clear::IDLE` (HU-0) and check `typed_input` freshness. Test: key, then away off in the same pass → nothing typed.

[major] away_team.rs:83-85 — `told` outlives a session-id change, so hang-up mode is lost without notice
Scenario: away and told, then auto-clear types `/clear`, or the run in the tab ends and a new one starts. The guard keys its marker by `session_id`, so the new conversation is not hung up, and the book (keyed by serial) never re-sends. `ready` also ignores auto_clear's `asked` window.
Fix: store `s.session_id()` when the command is typed. If the id changes while away, set `told=false, want=HangsUp`; while back, drop the entry. Add `!auto_clear.asked(serial)` to `ready` (un-gate it). Test it.

[major] ai_away_team_tests.rs — BASE-23: claims without tests
The `ready` guards (switch busy, auto-clear, planned restart, fallback step) have no test, and neither do findings 1, 4 and 5. Docs promise "never over text you typed", which finding 4 breaks.
Fix: add one test per guard, plus the tests named above.

[minor] away_team.rs:257-271 `take_update` — the clear relies on the key buffer, not on claude's input
Scenario: arrows or history recall (ignored by `away.line`), Esc-cleared input, or the shared cross-tab `away.line` can make Enter run the update. ctrl+u then deletes only up to the cursor, and a recalled prompt is erased. Also `limit_watch.typed_input(b"\r")` (mod.rs:2617) runs before the check, so it records a line as sent.
Fix: take the key only when `away::input_text` on screen equals the command and no dialog shows. Send `\x05\x15`. Call `take_update` before `typed_input`.

[minor] away_team.rs:68 `is_update` — `/update` is not taken, though `/hangs-up` and `/iam-back` are
Fix: accept `/update`, or say in docs that only the full form is taken.

The hand-off question: with vr-ide typing the command, the outcome is safe because vr-ide's hook, fallback and Stop cap mean nothing hangs. It is not deterministic (finding 2). With the user typing it, it breaks the hand-off (finding 1).

## Files read
crates/vr-ide/src/ai/{auto_clear,away,away_team,mod,plugin_src,plugin_src_tests,team_start,team_update,usage}.rs, ai_away_team_tests.rs, commands/slash.rs, i18n/en.toml, i18n/vi.toml, lib.rs, place_table.rs, docs/commands.md — all read.

## Rule check AW-4
| Rule | Result | Evidence |
|---|---|---|
| Correctness / edge cases | fail | findings 4, 5 |
| PTY typing only at true idle | fail | finding 4 (user key race), 5 (`asked`); switch/restart/fallback/clearing guards present |
| Once per period + flapping bound | pass | `Book::follow/due/mark`, book test |
| Only local plugin sessions | pass | `plugin_session`: TEAM_TOOL + place + `--plugin-dir`; scope: finding 3 |
| Remote untouched, one notice | pass | `remote()`, `remote_noticed` reset per period, test |
| User-typed toggle, no echo | pass | `typed_line` → `user_typed`, test; interplay finding 1 |
| ctrl+u for typed update safe | fail | finding 7 (minor) |
| update_now: FF-only, lock, timeout, verify, off UI thread | pass | `refresh()` → src_lock / fetch (Rewritten) / export before `plugin_advance`; own thread, `try_recv` poll; nothing queued |
| SEC-T1..T3 | pass | unchanged `reader`/`export` path |
| i18n en+vi | pass | `[away_team]`, `ai.team_update`, `[slash] team` |
| docs | pass | section + `/team` row; idle claim contradicted by finding 4 |
| Tests prove each claim (BASE-23) | fail | finding 6 |
| CLAUDE.md code decides | fail | finding 2 |
| BASE-1 / BASE-16 | pass | diff scoped; reuses `away::idle`, `type_line`, `refresh`, fixture |
| BASE-3 | n-o | red/green deferred to batch gate |

## Re-check (fix round 1, efb938b..3293180, D195)

Read only, runtime: pending gate. Files read: away_team.rs, away.rs, auto_clear.rs, mod.rs, usage.rs, ai_away_team_tests.rs, i18n en/vi, docs/commands.md (all of the round's diff).

| # | Status | Evidence | Red on efb938b |
|---|---|---|---|
| 1 | closed, but see R1 | `typed_line` marks told and sets `pending`; `pending_tick` turns away on after output past the line and `away::idle`; `/iam-back` turns away off at once | `a_typed_hangs_up_waits_for_the_hand_off_turn`: away was on at once, and `pending()` is missing |
| 2 | closed per D195 (docs only, plugin change held for user) | module doc and docs/commands.md bullet | n/a |
| 3 | closed | `hears(kind)` = `Kind::Team` only; team tabs keep `Kind::Team` on switch and restart (`ready.kind(team)`) | `only_team_starts_are_told` (no `hears`) |
| 4 | closed | `Facts::typed` = `auto_clear.typed_at` within `IDLE` (20 s), set in `send_typed` before the loop pass | `a_recent_key_in_the_tab_holds_iam_back`: old `ready` typed it on the first pass |
| 5 | closed | `Tab::id`, `seen_id` (away: re-tell; back: drop), `Facts::asked` | `the_book_follows_the_session_id`, `a_new_conversation_while_away_is_told_again` |
| 6 | closed | pure `wait(&Facts)` with one test per guard; restart guard integration test (no session id, so the restart stays planned) | the guard tests prove guards that were already there; the finding tests are red as above |
| 7 | closed | screen `input_text` and no dialog, `\x05\x15`, `take_update` before `limit_watch.typed_input` | `a_typed_update_runs_the_command_instead_of_being_sent`: old code sent `\r` for the screen-only case |
| 8 | closed | `is_update` accepts `/update` | `the_user_commands_are_read_from_whole_lines_only` |

New finding:

[major] away_team.rs `pending_tick` (`turned && super::away::idle(s, now)`) — a typed `/hangs-up` can leave away off for good
Scenario: `away::idle` requires `footer_idle`, an allow-list. Any other footer row means not idle: a background-agent or shell pill, the "Context left until auto-compact" notice, a narrow-panel cut. The user types `/hangs-up` in a team tab while the leader has background agents running (normal in a dev-team run). The hand-off turn ends with `✅`, but the footer still shows the pill, so `pending_tick` never fires. vr-ide's away stays off. Other team tabs never get hangs-up, and ordinary and worker tabs get no PTY fallback for permission prompts. With `ai_auto_away = false` this lasts the whole night; with the default it lasts until auto away fires 10 minutes later. No test covers it.
Fix: for the pending check, use a turn-over test that ignores the footer: output after the line, then `quiet`, no `dialog`, no `esc to interrupt`, and the input box shown (`start_screen == Ready`). Or cap the wait: no dialog on screen for N seconds after output → on. Add a test with a footer pill after the turn.

Verdict: CHANGES_REQUESTED AW-4: 1 finding (R1, major).

## Re-check 2 (fix round 2, 3293180..3f00437, D195 amended 14:55)

Read only, runtime: pending gate. Files read: away_team.rs, ai_away_team_tests.rs, docs/commands.md (all of the round's diff).

R1: closed. `turn_over` ignores the footer. The pill test (`a_footer_pill_after_the_hand_off_turn_still_turns_away_on`) fails on 3293180, because `away::idle` rejects the pill row. The dialog test and the timer test match the docs and the module doc.

New finding:

[major] away_team.rs `pending_tick` (`late && no_dialog(s)`) — the 120 s fallback fires in the middle of the hand-off turn, which brings finding 1 back
Scenario: the user types `/hangs-up`. The plugin collects the open points, running the commands the skill lists, and asks them in several AskUserQuestion calls of up to 4 questions each. The user takes a while to read and answer. More than 120 s after the line, the user answers one widget, and the model works for a moment before the next call: a spinner shows with `esc to interrupt` and no dialog. `late && no_dialog` is true, so away goes on in the middle of the turn. The next AskUserQuestion widget gets Esc and NUDGE from the PTY fallback, which is exactly what D195(1) is meant to prevent. Hand-off rounds longer than 2 minutes are the normal case: the timer starts at the line, not at the last answer.
Fix: the timer fallback should skip only the input-box test, not the turn test. Require `quiet(now)`, no dialog, and no `esc to interrupt` row (that is, `turn_over` minus the `start_screen` check), and/or start the timer at the last output or the last dialog close instead of at the line. Test: a turn agent that shows `esc to interrupt` past `PENDING_MAX` stays pending.

Verdict: CHANGES_REQUESTED AW-4: 1 finding (major).

## Re-check 3 (fix round 3, 3f00437..687ad9e, D198)

Read only, runtime: pending gate. Files read: away_team.rs, ai_away_team_tests.rs, docs/commands.md (all of the round's diff).

Re-check 2 finding: closed. `pending_tick` is now `turned && turn_over(s, now, !late)`. Past `PENDING_MAX`, only the `start_screen == Ready` check is dropped. Quiet output, no dialog and no `esc to interrupt` are still required, and the `late && no_dialog` branch is gone. So a running hand-off turn (spinner between two questions) can no longer turn away on, at any age.

`a_running_turn_keeps_the_typed_hang_up_pending_past_the_timer` would fail on 3f00437: the screen is quiet after 1 s, shows no dialog, and is past `PENDING_MAX`, so the old `late && no_dialog` turned away on. The existing tests still hold: footer pill → on; open widget past the timer → pending; reply without the input box → on by the timer.

The module doc and docs/commands.md match the code. Nothing new opened.

Verdict: APPROVED AW-4.
