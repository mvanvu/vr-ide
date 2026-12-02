# Review M5c (code + security)

Verdict: **APPROVED** (one minor, no blocker/major; security: SECURE)

Scope: `git -C .claude/worktrees/m5c diff e1d47dc..HEAD` (commit 14b7838).
Reviewer's tools: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/ai/mod.rs | read (diff + start_run 1285-1403, leader_overrides) |
| crates/vr-ide/src/orch/runtime.rs | read (diff + pin_run / pin_run_with_overrides) |
| crates/vr-ide/src/orch/tools/monitor.rs | read (diff + GrantView/fill_baseline, Desk::view, start_leader_view, new_overrides) |
| crates/vr-ide/src/ai/team_native_tests.rs | read |
| callee followed: orch/mon_override.rs for_leader / snapshot_text / sort_blocks; orch/tools.rs pin_run_with_overrides / drop_pin | read |

## Questions from the brief
- **Override appended after the prompt listing becoming baseline?** No. `start_run` passes `overrides.kept` (from the same `list()` call that built `prompt`, mon_override.rs:860-888) to `pin_workers` → `Some(kept)` on both paths. `fill_baseline` reads the file only while `overrides_at_start.is_none()` (monitor.rs:212), and production no longer passes `None` anywhere (the only `pin_run`/`start_leader_view(None)` callers are tests). A `monitor_status` that ran before the pin would create a view from a later read, but `start_leader_view` then `insert`s and replaces it with the prompt keys — the appended override is listed again, never silently acknowledged.
- **Token check strictness:** `Orchestrator::start_leader_view` (runtime.rs:391-403) has the same `(tools, server)` + `key_of(token)` guard as `pin_run_with_overrides`; an unknown/revoked token gives false and no view.
- **`Some({})` vs `None`:** listing error / missing state/run/sid → `kept` empty → `Some({})` → `new_overrides` lists every kept entry (correct: the prompt had none). `None` stays "no baseline yet" (fill later, list nothing meanwhile), now reachable only from tests. `prompt` and `kept` cover the same entries (`snapshot_text` joins exactly `listing.kept`).
- **Starts twice / not at all:** one `pin_workers` call per bound grant; the unbound and no-settings paths retire the grant before it and recurse with `native=false`, so no grant, no view. No view only when no orchestrator or the token is gone (by design). The second call in test 1 is a deliberate re-pin in the test.

## Findings
[minor] crates/vr-ide/src/ai/mod.rs:1455,1460 — misleading log pair on the early-return path
Scenario: no snapshot commit/plugin source and the token already revoked → logs "snapshot was not pinned" then "session ended before its snapshot was pinned", although no pin was attempted; when it succeeds, "not pinned" alone hides that the leader view did start.
Fix: on the `_` arm log "leader view started without a pinned snapshot", and make the `!started` message say "the leader's session ended before its monitor view started".

## Tests
Reviewer ran the targeted set (`-- ai::team_start orch::tools::monitor orch::mon_override orch::runtime`): `92 passed; 0 failed`, exit 0, including the 3 new tests. The developer's red1 mutation log (None / no view on the early return → 3 FAILED) shows the tests guard the wiring.

## Rule check M5c
| Rule | Status | Evidence |
|---|---|---|
| SEC-M3 | pass | No change to report_findings, roles or proposal validation; the diff touches only the leader baseline wiring |
| SEC-M8 | pass | monitor_status/ack role checks unchanged; the baseline affects only which override entries are listed to the leader role (new_overrides, monitor.rs:625) |
| AC-M13 | pass | Override approved after the leader's prompt listing (or with an unreadable listing at start) is listed by the next monitor_status: baseline = prompt keys / `Some({})`; tests team_start_native_leader_override_baseline_is_its_prompt_listing, team_start_with_an_unreadable_override_listing_keeps_an_empty_baseline pass |
| BASE | pass | BASE-1 scope = 4 files of F4; BASE-3 red1 mutation in notes; BASE-4/5 trimmed outputs + reviewer rerun 92 passed; BASE-9 token guard identical to pin_run_with_overrides; BASE-16 reuses ToolEnv::start_leader_view / ForLeader.kept; BASE-6 comments English, no bug history |
| COST | pass | No heavy work added on the start path (one HashSet collect from an existing Vec); no extra file read |
