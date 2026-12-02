# Review T4b (team): code + security

Diff: `git -C .claude/worktrees/team-t4b show dfbf5b8` (base ead0689).
Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/ai_team_tests.rs, ai_switch_tests.rs: no tests for the new waiting-check guards
Scenario: the new `team_start` list keeps a check alive across loop passes, and its answer is routed by `serial` (`restart_team` mod.rs:1325, `switch::ensured` switch.rs:932) and by phase (`ensured` returns unless `Phase::Ensuring`). The notes list these as handled states: tab closed while its Restart/Switch check waits, another switch taking the tab, the tab getting a run of its own, window quit. No test covers any of them. Mutations such as `restart_team` resolving `app.ai.active` instead of the serial, or `ensured` skipping the phase check, pass the whole suite (red.log has no such case). With those mutations, a team run starts in the wrong tab or over a switch that is already running, under the wrong account hold. The code is correct today, but this is a changed behavior with no test.
Fix: add tests that (a) close the team tab while its Enter-restart check and its switch check wait, then settle: nothing is spawned, `lock_free(&state)`, and the target account can be held exclusively; (b) give the tab a run of its own, or put its switch in another phase, before the answer: no second spawn; (c) drop `app.ai.team_start` (as quit does) while a check waits: the lock is free once the worker ends. Add a red mutation for (a).

[minor] crates/vr-ide/src/ai/restore.rs:233 (`reopened`) and :43 (`capture`): tab order is wrong when two or more team tabs are restored and their checks answer out of order
Scenario: saved tabs [team A (index 0), team B (index 1), ordinary C]. C is reopened at once, so `sessions = [C]`. Each check runs on its own thread, so the order of answers is not fixed. If B answers first, it goes in at `min(1, 1) = 1`, giving `[C, B]`. A then goes in at 0, giving `[A, C, B]`. A save while A still waits writes the same wrong order. No user data is lost, but the tab order differs from the saved one. The restore test has only one team tab.
Fix: insert at `job.index` minus the number of `Then::Restore` jobs still waiting with a lower index (in both `reopened` and `capture`). Or hold a Restore answer in `poll` until every Restore job with a lower index has finished. Add a test with two team tabs whose answers come in reverse order.

[minor] crates/vr-ide/src/ai/restore.rs:217 (`reopened`, Err arm): a transient `TeamError::Busy` at restore drops the saved team tab, but the notice says "try again"
Scenario: `main.rs:118` starts this process's own `cleanup_at_start` (exclusive flock) at the same moment `from_session` queues the team check (shared flock, 2 s wait, `LOCK_WAIT`). If the `/proc` scan takes more than 2 s (the D-state case that `cleanup_at_start` documents), the check answers Busy. The tab is not reopened and is not written back, so the next `--session` does not offer it. The conversation still exists in claude's history, but vr-ide no longer has its id. This follows the existing rule that a tab which cannot reopen is not written back. Only the cause is transient here, and the notice invites a retry that the user cannot do.
Fix: on `TeamError::Busy`, keep the saved entry. Either requeue the check once after a short delay, or keep the `Reopen` in the file (like the waiting tabs in `capture`) until a check that is not Busy answers. Otherwise, word the notice so it does not promise a retry. Decision for the leader: accepting this for P1, alongside the D106 hung-FS item, is reasonable.

Checked and found correct, no finding:
- `--plugin-dir` and the prompt on each path, against SEC-T11/D106 (`kind_args` via `spawn::again`/`Start`):
  - switch with an id: Id, no prompt; without an id: New, with the prompt.
  - restore with an id: Id; without an id and with accounts: New, with the prompt; `--continue`: no prompt.
  - Enter-restart by id: no prompt; fresh restart after a refused id: New, with the prompt.
  - `--` comes only before the prompt.
- The lock is dropped in `finish` after each dispatch, and on quit when the receiver drops.
- Account holds are released on the failure of `ensured` (Err) and of `run`.
- `busy()` covers `Ensuring`, so Enter, a manual switch and the D90 wait all keep out. `ending()` covers it in `tick`. D90/D94 `move_on` reaches `start` → `Ensuring` unchanged.
- Session file: `kind` is cleared unless it is `"team"`. Hand-written `plugin_dir`/`args` are not read (no `deny_unknown_fields`). Only a claude tab reopens as team.
- `session.team` is set only for `Kind::Team` of the claude tool, so codex and gemini are never team.
- The UI thread does no copy check.
- Riders 1–4 are present.

## Files read
- crates/vr-ide/src/ai/mod.rs: read
- crates/vr-ide/src/ai/restore.rs: read
- crates/vr-ide/src/ai/spawn.rs: read
- crates/vr-ide/src/ai/switch.rs: read (plus `advance`, `watch`, `tick`, `wait_over`, `to_account` as callers)
- crates/vr-ide/src/ai/team_start.rs: read
- crates/vr-ide/src/ai_switch_tests.rs: read (new tests)
- crates/vr-ide/src/ai_team_tests.rs: read (new tests, skimmed helpers)
- crates/vr-ide/src/app_workspace.rs: read
- crates/vr-ide/src/i18n/en.toml, vi.toml: read
- crates/vr-ide/src/session.rs: read
- crates/vr-ide/src/session_tests.rs: read (new tests, skimmed)
- Followed: ai/team.rs `ensure_with`/`TeamLock`/`cleanup_at_start`, main.rs:110-165, event_loop.rs:290

## Rule check T4b
| Rule | Status | Evidence |
|---|---|---|
| BASE | pass | scope = row + riders; notes with progress, reuse table, red ×9 RESTORED (red.log), crate 1654/0 + guard exit 0 (crate.log); test gap filed as major above |
| COST | pass | related run 582 direct, crate/guard once via run-heavy; nothing left running (replay.log) |
| AC-T3 | pass | switch/restore/Enter-restart/fallback-to-new tests + replay starts 2–4 each carry one `--plugin-dir` pair |
| AC-T7 | pass | `enter_restart_of_an_ordinary_tab_gets_no_plugin_dir`; restore tabs with kind "x" / gemini "team" get none; `spawn_started` = `spawn_kind(.., Ordinary)` |
| SEC-T8 | pass | path only from `ensure_locked` via `finish` → `&Path`; not stored in `AiSession` or the session file |
| SEC-T9 | pass | `session.rs` sanitize clears non-"team"; round-trip test shows `kind` only; unknown fields ignored |
| SEC-T11 (D106) | pass | prompt only on `Start::Mode(New)`; by-id and `--continue` none; `--` only with the prompt |
| SEC-T12 (rider) | pass | `session.team` requires tool `claude`; restore requires `s.tool == TEAM_TOOL` |

CHANGES_REQUESTED

## Round 1 re-check

Diff: `git -C .claude/worktrees/team-t4b diff dfbf5b8` (ai/mod.rs, ai/restore.rs, ai/team_start.rs, ai_team_tests.rs, ai_switch_tests.rs). All five files read. Targeted run of the 8 new tests: `8 passed; 0 failed`. r1/red.log: 7 mutations, each FAILED, then RESTORED.

1. **Waiting-check guards (major): fixed.** Five tests:
   - tab closed during the restart check: no spawn, the ordinary tab now at its index is untouched, lock free;
   - tab closed during the switch check: no `start personal`, both holds and the lock are free;
   - a late restart answer arriving over a run: same pid;
   - a late `ensured` during `Phase::Starting`: no second run, the prompt is typed once;
   - the waiting checks are dropped: the worker frees the lock.

   Both of my mutations go red: `restart-team-uses-active` and `ensured-no-phase-check`.
2. **Restore order (minor): fixed.** `reopened` inserts before the first tab whose `restore_pos` is `None` or greater than its own. `capture` places waiting and kept jobs by the same key, and the inserted keys keep the list sorted. I traced [A, B, C] with B answering first: the tabs are [B, C], then [A, B, C], and a save made while A still waits gives [A, B, C]. The test covers both, and red `restore-order-by-index` goes red.
3. **Busy at restore (minor): fixed.** `tries` 0 → retried once. A second Busy goes to `restore_kept`, and `capture` writes it back unchanged (kind only, so SEC-T9 holds). One warning: `Not reopened: claude (another vr-ide is removing old team copies); kept in the session for the next start`. It matches the notes and the test, and the `busy-no-retry` and `kept-not-written` mutations go red.

New finding:

[minor] crates/vr-ide/src/ai/restore.rs:271: the kept-tab warning names "another vr-ide" as the cause
Scenario: the usual cause at `--session` start is this process's own `cleanup_at_start` (main.rs:118), which the doc comment on `reopened` itself admits ("or this one's at start"). A user with a single window reads a cause that does not exist. No change in behavior.
Fix: "…(old team copies are being removed); kept in the session for the next start".

**docs/team.md (master), Accounts section:** it still holds. The sentence "The same holds after restoring sessions at start and when you press Enter to restart an ended session." (lines 33–34) says that a restored team tab stays a team tab, which is still true. It does not promise that every tab reopens. The busy case is not mentioned. That is optional detail, not a contradiction. If the leader wants it covered, add after line 34: "If the team copy is busy at start (old copies being removed), the tab is not reopened this time and stays in the session for the next start."

APPROVED
