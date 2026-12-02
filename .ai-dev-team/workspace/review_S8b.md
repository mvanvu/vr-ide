# Review S8b — the rest of the AI features per place

Worktree /home/rainy/DEV/vr-ide/.claude/worktrees/s8b, team/s8b @ ef0d108 (commits 56092eb, ef0d108), `git diff master...HEAD`.

## Verdict: APPROVED (4 minor findings, none blocks the merge)

## Findings

1. [minor] crates/vr-ide/src/ai/board_tab.rs:228 — the active-place refusal sits inside `show`, which session restore also calls (`ai/restore.rs:148` `restore_view`).
   Scenario: after S11 restores SSH places, a session whose active document is on an SSH place, with a saved team Board/Agent view, restores like this: `show` warns "The team board is not available...", `restore_view` then adds `session.view_missing` ("board or task gone"), which is wrong, and `capture_view` returns `None`, so the next session save drops the saved view. This cannot happen on master (no non-window SSH place exists in production) or on team/ssh-ws before S11.
   Fix: move the active-place check to the command entry points in `commands/team.rs` (`board` and the `team.agent` fn, as S9 did for `import_board` at commands/team.rs:63). That also closes the `agent_tab::show` gap the developer deferred. `restore_view` should hold the view while the active place is SSH. Otherwise add a carried note to S11.

2. [minor] crates/vr-ide/src/i18n/en.toml:1163, vi.toml:1159 — `[away_place].waiting` is phrased only for several sessions.
   Scenario: one session waits, so the text reads "Away mode: claude@work wait for their SSH workspace to reconnect" in en, and "...claude@work đang chờ workspace SSH của chúng ... các phiên này" in vi. One session is the common case.
   Fix: put the list last, so the sentence reads right for any count. en: "Away mode: waiting for the SSH workspace to reconnect: {sessions}; nothing is sent to them until it is connected again". vi: "Treo máy: đang chờ workspace SSH kết nối lại: {sessions}; vr-ide không gửi gì cho các phiên này cho tới khi kết nối lại". The vi term "Treo máy" matches `[away]`.

3. [minor] crates/vr-ide/src/ai_away_tests.rs:618 `live_state` — BASE-16. This is the seventh hand-built `SshState::Live` over the testkit (remote_ai_tests.rs:989, slash_tests.rs:1356, remote_terminal_tests.rs:705, remote_search_tests.rs:359, remote_git_tests.rs:615/829, explorer_tests.rs:1902).
   Fix: add one `#[cfg(test)]` helper next to `Places::test_add` in places.rs (for example `test_set_live(id) -> guards`). Moving the copies over can be a later sweep.

4. [minor] crates/vr-ide/src/ai/away.rs:1351 `note_waiting` — no test covers the documented "a later drop is said again". `away_skips_place_not_live` covers disconnected → live only.
   Scenario: if a regression changed `app.away.waiting = ...` to a union, the session would never be listed again after a second drop, and no test would fail.
   Fix: extend the test: disconnect again (`state = Disconnected`) → exactly one more `waiting` notice → live → answered.

## Questions from the brief

- **Q1 (away and m5).** Liveness is read from `s.tab.place()` (away.rs:1265), so a LOCAL leftover tab in an old remote window stays reachable. A session that is not live loses its watch and gets no read and no write. Indexes and labels are taken in the same pass with no change to the sessions in between, so the notice cannot name the wrong session. A tab restarted after a drop keeps its serial and starts from a fresh watch. A dead tab is `!running()` and gets skipped. "Live" includes reconnecting under the supervisor, which is the plan §2 model (two states). Whether a write during that window can reach a stale screen depends on how the link handles it, which S10b owns: uncertain, no finding.
- **Q2.** `limits::check` and `auto_clear::tick` skip non-LOCAL sessions before any screen read or hand-off path. `switch::tick` already skips them (S8a). The tab menu builds no Account or Remove rows for them, so no local account can be switched for a server session.
- **Q3.** Menu rows follow `session_place`. Pass.
- **Q4.** Team start and the board are refused by `allowed_at(rule, active_place())` with the place table's own notice. Without the refusal, `start_folder` would still be LOCAL, so the plan §3 refusal is a choice and not a safety need. It stays as planned.
- **Q5.** `!window_place().is_local()` equals `is_remote()`: `become_remote` fails when `map_window_place` returns None, and only `become_local` unmaps. The runtime serves `app.root()` = `App.workspace`, which holds LOCAL roots only in a local window, and orch/ reads no active place. Safe.
- **Q6.** Leaving the window-level SEC-R19 checks on `is_remote()` is fine: they guard the local state folder only in an old remote window, and the per-session checks were added inside the loops. `start_again` needs no place check: plans are made only for tabs that are `!tab.is_remote()` (away.rs:962/980), and a tab's place never changes between LOCAL and SSH (`set_place` only in ai/remote.rs start/restart, same place).
- **Q7 (B5).** On master the only SSH place is the window's, and it is always `Live` (production builds `Disconnected` only in `test_add`). `session_place` gives the same result as the old expressions, and the refusals come after the `is_remote()` early returns. Neutral.
- **Q8.** `a_remote_session_gets_the_screen_fallback_and_a_place_notice` only gained the live-state setup. Its assertions are unchanged and nothing was loosened. The disconnected case is now the new m5 test.
- **Q9.** The mutation grep on `master...HEAD` added lines is empty (exit 1). The red proofs map one mutation to each changed decision.
- **Q10.** See finding 2. The vi wording is otherwise natural and consistent.
- **Q11 (USER-13, D125).** Code makes every decision: skip, list, resume, refuse and keep running. Nothing is left to the model or the user. I read no account, credential or state store.

## Rule check S8b
| ID | Status | Note |
|---|---|---|
| USER-13 | pass | all decisions in code (Q11) |
| D125 | pass | tests use tempdirs; not read by the reviewer |
| D137 | pass | own `[away_place]` block |
| B5 | pass | Q7 |
| SEC-S1 | pass | per-session or per-tab place in every changed decision |
| SEC-S2 | pass | waiting set and watches keyed by serial |
| SEC-S3 | pass | team and board refused; limits and menu skip server sessions |
| m5 | pass | `away_skips_place_not_live`; finding 4 is a coverage gap only |
| BASE-16 | pass (minor) | finding 3 |
| BASE-10/14/15/19 | pass | notes carry the commands and the results |
| SEC-S4/S6/S7/S9, SEC-S5 | n-o | other rows / untouched |

## Files read
- crates/vr-ide/src/ai/auto_clear.rs — read
- crates/vr-ide/src/ai/auto_clear_tests.rs — read
- crates/vr-ide/src/ai/away.rs — read
- crates/vr-ide/src/ai/board_tab.rs — read
- crates/vr-ide/src/ai/limits.rs — read
- crates/vr-ide/src/ai/tab_menu.rs — read
- crates/vr-ide/src/ai/team_native_tests.rs — read
- crates/vr-ide/src/ai/team_start.rs — read
- crates/vr-ide/src/ai_away_tests.rs — read
- crates/vr-ide/src/ai_switch_tests.rs — read
- crates/vr-ide/src/i18n/en.toml — read
- crates/vr-ide/src/i18n/vi.toml — read
- crates/vr-ide/src/orch/runtime.rs — read
- crates/vr-ide/src/remote_ai_tests.rs — read
