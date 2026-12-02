# Review R1 — run report (usage/switch log + report builder)

Scope: `git -C .claude/worktrees/r1 diff master...team/r1` (feature commit 7eaacb3, merge 94d98d2 with FL4 8c13b34).

## Verdict: CHANGES_REQUESTED

## Major

[major] crates/vr-ide/src/ai/run_report.rs:411-431, 253-389 — D-R1-2 rejected: the "run" report lists events from every project and every earlier run
Scenario: the log is one file per machine (`<state>/ai-run-log`). Run A in repo X switches accounts twice; a day later run B in repo Y finishes with no switch → Y's `run-report.md` lists A's two switches and A's usage readings (first reading = a day earlier) as if they were B's. The size rotation also drops the oldest events of a long run without the report saying so, so "every switch" cannot be trusted either way. The reason given ("a markdown board has no run start times") does not hold: the JSON board has `Runtime::started_at` per row when vr-ide orchestrated, and vr-ide itself starts the team (`team_start::start`), so code can decide the window (USER-13).
Fix: append a `Run { at, repo }` event (repo as a hash or canonical path) when vr-ide starts a team for a folder, and have `build` keep only events at or after the latest start for that repo (else the earliest `started_at` of the board, else all events with a sentence saying so). Write "the log covers <first event time> onward" in the report, so a rotated-out start shows.

[major] crates/vr-ide/src/ai_switch_tests.rs:3015-3018 — the AC-T15 test still does not wait for the first switch to finish before the menu switch
Scenario: `e.switched(i, Some("personal"))` uses the FL4 loop wait, but then `e.settle(i, "ACCT:personal")` is a plain `wait_for` plus two steps. Under load the new run's continue prompt has not been typed yet (the switch is still in its watch phase), `menu_choose` lands on a "switch under way", and the second `e.switched(i, Some("work"))` times out. The developer saw this exact failure in 4 of 5 group runs ("log stops at start personal"), and it has not been run again since the merge. FL4 fixed the same gap in its tests with `until_screen`.
Fix: replace the `settle` line with `e.until_screen(i, &format!("GOT:{PROMPT}"));` (the fake prints this when the prompt arrives), then `menu_choose`. Re-run the test under load (QC).

## Minor

[minor] crates/vr-ide/src/ai/run_report.rs:128-137 with ai/team.rs:192-211 — the report can write the absolute state path into the repo
Scenario: state folder is group-writable (D-R1-3) → `run_log::read` errors with `/home/<user>/.local/state/vr-ide is writable by group or others` → that text goes into `run-report.md`, a file in the repo that may be committed. It exposes the local user name and path.
Fix: in the report, say `vr-ide's state folder` (or `<state>/ai-run-log`) and keep the full error for the notice only.

[minor] crates/vr-ide/src/ai/run_report.rs:506-531 — the warning repeats on every board change after the board is all done
Scenario: once all done, any later write of `02_tasks.md`/`board-main.json` (a runtime field, the leader's final edit) makes the report older than the board → rewritten → another "Every task on the board is finished" warning, which stays in the list while the user is away.
Fix: remember the all-done state per repo in `Watch` and warn only on the change from not-all-done to all-done (still rewrite quietly).

[minor] crates/vr-ide/src/orch/accounts.rs:571-583 — team switches are logged with less than vr-ide knows
Scenario: the worker move after a limit logs `limited_until: None` and `away: false`, even though `record()` has just stored the reset time and away mode can be on → the report shows "usage limit" with no "until" and no "while away" for team moves.
Fix: pass the reset that `record` computed and the away flag (or document that the orchestrator thread cannot see away) into the event.

[minor] crates/vr-ide/src/ai/run_report.rs:206-235 — spec item 13 fields are left out with no decision recorded
Scenario: item 13 asks for per-row start and done times and the user's pending confirmations. `Runtime::started_at` exists but is not shown. D-R1-4 covers only "disk cleaned".
Fix: add a start column from `started_at` (blank for md-only boards), or record a decision that defers these fields.

[minor] tests — the new security paths have no tests
Scenario: `store::write_team_file` (a link at `run-report.md` is replaced and not written through; a linked `.ai-dev-team/workspace` is refused) and the team-switch log in `orch/accounts.rs` have no tests. In `run_report_is_written_by_code_when_the_board_becomes_all_done`, the "Written once" step passes because of `seen` (the board stamp did not change); it never reaches the `report >= newest` check.
Fix: add a test for a link at `run-report.md` pointing to a file outside the repo (the target stays unchanged) and a test where the board is touched after a newer report; add a move_workers test that asserts the logged Switch.

## Checked, no finding
- All-done detection is done by code (`all_done`: every row done/dropped/split, at least one done; an empty board is not done). No model is involved (USER-13 pass).
- Log: one `write_all` of at most 1 KiB under O_APPEND + a folder flock. The cap check and rename happen under the lock, so at most 2 × 512 KiB on disk. The read is bounded (cap + LINE_MAX per file). A cut, long, non-JSON or out-of-bounds line is skipped and counted. Every field is validated on write and on read.
- Security: `<state>/ai-run-log` is 0700 and the files are 0600. Everything is opened no-follow relative to fds, with owner and type checks, and `check_root` refuses a group/other-writable state root (D-R1-3, consistent with `<state>/team`). Usage comes only from the validated report in `limits::on_report` and switches only from `switch::run` and `move_workers`. No account store is read (D125). The report shows only account labels (`claude@work`), percentages and times, with cells escaped. It is written by temp file + rename under the workspace flock, so a link is replaced, never followed. It is written only to `Root::local()` folders: `tick`/`command` return early in a remote window, and `/team report` / `team.report` are LocalOnly (refused while an SSH place is active). A server place is never written.
- Event-loop cost: once per 5 s, about 3 opens and a stat per local root. The board is parsed only when its stamp changed and no newer report exists. Acceptable.
- i18n: en and vi complete, and the Vietnamese reads naturally ("Báo cáo tổng kết", "hết hạn mức (tới …)", "lúc bạn vắng mặt").
- D-R1-1, D-R1-3, D-R1-4: agreed. D-R1-2: rejected (major 1).

## Rule check R1
| ID | Status | Evidence |
|---|---|---|
| AC-T15 | fail | Content and trigger are correct (run_report_tests); the two-switch test is not stable under load (major 2) and the report is not scoped to the run (major 1) |
| USER-13 | pass | trigger, all-done check, reasons and contents are decided by code; no model |
| D125 | pass | no reads of account or credential stores; tests use temp state |
| D-R1-3 / SEC (state folder) | pass | open_dir/check_root, 0700/0600, no-follow, owner check; run_log_refuses_links_and_out_of_bounds_events |
| Local-only write | pass | Root::local only, place table LocalOnly, is_remote guards |
| BASE-19 | fail (self-reported, minor) | progress lines were not kept per step |

## Files read
- crates/vr-ide/src/ai/run_log.rs — read
- crates/vr-ide/src/ai/run_log_tests.rs — read (assertions)
- crates/vr-ide/src/ai/run_report.rs — read
- crates/vr-ide/src/ai/run_report_tests.rs — read (trigger tests and helpers)
- crates/vr-ide/src/ai/limits.rs, ai/mod.rs, ai/switch.rs — read
- crates/vr-ide/src/ai_switch_tests.rs — read (new test + FL4 helpers)
- crates/vr-ide/src/commands/slash.rs, commands/team.rs, event_loop.rs — read
- crates/vr-ide/src/i18n/en.toml, vi.toml — read
- crates/vr-ide/src/orch/accounts.rs, orch/store.rs — read
- crates/vr-ide/src/place_audit_tests.rs, place_table.rs, docs/commands.md — read

---

# Round 2 — fix round 1 (53bd5ad, diff 94d98d2..team/r1)

## Verdict: APPROVED

## Round 1 findings
| Finding | Status | Evidence |
|---|---|---|
| Major 1: scope of the run (D-R1-2) | closed | `Event::Run { at, repo }` is logged from `team_start::start_new` after a team tab started. `run_report::since` takes the latest Run of this folder's key, else the earliest board `started_at`, else all events, and the report says which one applies. Every report says how far back the log goes. Tests: `run_report_covers_the_events_from_this_folders_latest_team_start` (red proof recorded) and `slash_team_starts_...` asserts the Run event. |
| Major 2: two-switch test wait | closed | `e.until_screen(i, &format!("GOT:{PROMPT}"))` now replaces `settle` before `menu_choose` (ai_switch_tests.rs:3016-3018). Passed 5/5 alone and 85/85 in the module at 26 threads. |
| Minor: state path in the report | closed | The report now says only that the log could not be read. The error goes into the `log_read_failed` notice. Test: `run_report_keeps_local_paths_out_of_the_report`. |
| Minor: repeated notice | closed | `Watch::done` keeps the all-done state per folder, so the notice comes only on the change to all done (or at the first look). A write failure is always reported. Test `run_report_notice_comes_only_when_the_board_becomes_all_done` also reaches the `report >= newest` branch through set mtimes. |
| Minor: team switch fields | closed | `record()` returns the reset and `move_workers` logs it; the wait-ended path logs `None`, which is correct because the reset has passed. `away` comes from the state file. Test: `a_team_switch_is_logged_with_its_reset_and_away_mode`. |
| Minor: spec item 13 fields | closed | New "Started" and "Merged at" columns and a "Waiting for you" section. The rest is recorded in D156. |
| Minor: missing tests | closed | `write_team_file_replaces_a_link_and_refuses_a_linked_workspace` (the link target stays unchanged; a linked workspace is refused and nothing is written there), the team-switch test above and the notice test. |

## Judgements
- **D154 as implemented: agreed.** One consequence to know about: a second `/team` in the same folder mid-board (rather than a restore) starts a new window, so earlier switches leave the report. The report says "covers the team run started at <time>", so the cut is visible, not silent. Acceptable.
- **D-R1-5: agreed.** Code shows only what it knows (the refused count of the current away period plus blocked rows). A per-prompt list needs away mode to log each refusal, which is out of R1 scope.
- **D-R1-6: agreed.** The column is named "Merged at", so it does not claim more than it holds. md-only rows are blank.
- **Known limit (usage/switch events carry no repo): agreed.** Usage is per account, so it is shared across folders by nature. Two team runs in different folders at the same time are rare, and the report states its window.
- **`ai::away::state_of` from the orchestrator thread: sound.** It does an lstat, then an O_NOFOLLOW open with a regular-file check, reads at most STATE_MAX, and only parses a bool. The file sits in vr-ide's own state folder, which `check_root` already guards for the log. The worst case is a wrong `away` flag in a report line. Cost: one small read per team switch.
- **`Run { repo }` key: sound.** It is the first 16 hex of SHA-256 of the canonical path (`mon_store::repo_key`, reused, not duplicated). Both the write and the report call `canonicalize`, so the keys match. The key is validated on write and read as exactly 16 chars of `[0-9a-f]`; a path, uppercase or a short key is refused (test). It lives only in the private state log, never in the report.
- **"Waiting for you": fine.** Row text is escaped as elsewhere. The section shows nothing that is not in vr-ide's own state, and the Vietnamese reads naturally.

## Minor (optional, does not block)
[minor] crates/vr-ide/src/i18n/en.toml `run_report.waiting_refused` — "{n} prompts were refused" reads "1 prompts were refused" when n = 1. Fix: "Prompts refused while you were away: {n}." (the vi text has no plural, so it is fine).

## Rule check R1 (round 2)
| ID | Status | Evidence |
|---|---|---|
| AC-T15 | pass | run_report_tests (10), two-switch test stable (5/5, 85/85 at 26 threads) |
| D154 | pass | Run event + `since()`; scope test with red proof |
| USER-13 | pass | the scope, the notice change, the waiting section and team-switch fields are all decided by code |
| D125 | pass | reads only vr-ide's own state (run log, away state file); no account store |
| Local-only write / links | pass | `write_team_file` link test; `Root::local` only |
| BASE-19 | pass | a progress line after each step |

## Files read (round 2)
- run_log.rs, run_log_tests.rs, run_report.rs, run_report_tests.rs (new tests), team_start.rs, ai_switch_tests.rs, ai_team_tests.rs, i18n/en.toml, i18n/vi.toml, orch/accounts.rs, orch/store.rs — read
- Callees: ai/away.rs `state_of`, orch/mon_store.rs `repo_key` — read
