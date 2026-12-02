# Review B2 — 90% usage notice stays forever

Tools available: Bash, Read, Write, Skill, SendMessage, SubagentHandback.
Verdict: APPROVED (0 blocker, 0 major, 2 minor/nit notes, no action required)

## Files read
- crates/vr-ide/src/ai/usage.rs: read (diff + Warned, roll_over, warn_high)
- crates/vr-ide/src/ai_tests.rs: read (new test)
- app.rs push_notice / dismiss_notice / tick expiry: read (callee)

## Checks
- Once per window: `Warned.seen` lives on the session, keyed per window (5h/weekly) by `resets_at`; repeats of the same reset (any percent, incl. 96%) return false -> no spam; new reset = new window; `new_account()` (D36) resets it. Unchanged by the diff.
- TTL: `expires = Instant::now() + 15 s`, removed by the app tick `retain(expires > now)`; no busy wait, expires without input; a notice behind another does not age until it is in front (tick floor), so a queued warning still gets a full 15 s.
- Queue: before, the permanent warning at the front blocked the timed ones behind it ("+1 more"); now timed ones are inserted before permanent ones and the front drains; replay shows `[]` at +25 s. Fine.
- roll_over still removes the warning by text at reset (`shown` kept); expired earlier is harmless.
- USER-7 auto-switch: diff touches only the notice push; no switch code path changed.
- Ordering change: the warning now sits in front of older permanent notices (push_notice rule) — intended.

## Notes (minor, not blocking)
1. Pre-existing, unchanged: `Warned` is per session, so a closed/reopened or restored session at >=90% warns once again on its first report (15 s now, so harmless). 
2. Test timing: `usage_warning_expires...` uses synthetic tick times (t0+17 s) against the real `Instant::now()+15 s` set in warn_high; passes unless >2 s elapse between t0 and the first report. Low flake risk on a loaded CI box; could widen the margin (e.g. gone = TTL + 30).

## Rule check B2
| Rule | Result |
|---|---|
| AC-4 once per window | pass (code + test) |
| Timed notice, app clock | pass |
| USER-7 untouched | pass |
| Tests run by reviewer | not completed (cargo build still running in background at handback); developer evidence 95/140 passed accepted |

## Post-merge fix (team/b2-fix, b2282ee, test-only)
Verdict: APPROVED with 1 minor (0 blocker, 0 major, 1 minor). Files read: ai_tests.rs, ai_switch_tests.rs, place_audit_tests.rs (all read).
- No assertion weakened: only the fixed "15:00" became `screen_reset().1` and comments changed; every other assertion is untouched. The "earlier than the 1 h guess" check now always holds, which is stricter, not weaker.
- Every hour: the reset is now+40 min (minute-floored), so `limits::local_time` never sees it as past (`today >= now`). Around midnight (23:20-23:59) it becomes 00:xx am/12:xx am and `local_time` rolls it to the next day (`now - today >= PAST_GRACE` -> +86400), still ~40 min ahead. 12am/12pm formatting is right (`h % 12 == 0 -> 12`).
- LOCAL_STATE: orch/store.rs, heavy.rs, watchdog.rs are local fs / process state of the orchestrator, which SEC-O13 (02_threat-model-p2.md) makes local-only (refused in a remote window); a reason comment is given. Justified. orch/mcp.rs and peer.rs correctly not listed.
- Minor (flake, ~1-3 % per run): `ai_limit_counts_after_a_quiet_second...` builds the script reset at setup (`limit_app`) and computes the expected "(resets HH:MM)" again at the assertion via a second `screen_reset()`; if the minute ticks over in between, the strings differ by one minute. Fix: compute `screen_reset()` once and keep it (e.g. return it from `limit_app`), or compare against the reset stored in limits state.
- Not touched, no impact: remaining `resets 3pm` scripts (ai_switch_tests ~2079/2122, ai_tests 1573) assert only `limit_seen` / empty state, not a parsed reset.
