# Review T4c (team) — busy copy check retry at a team tab's switch

Diff: `git -C .claude/worktrees/team-t4c show ba0e7df`. Targeted run: `cargo test -p vr-ide --lib -- ai_switch ai_team` → 108 passed, 0 failed.

## Files read
- crates/vr-ide/src/ai/switch.rs — read
- crates/vr-ide/src/ai/team_start.rs — read (plus check/poll/finish/finish_first context)
- crates/vr-ide/src/ai/team.rs — read
- crates/vr-ide/src/ai/restore.rs — read (plus reopened busy branch for parity)
- crates/vr-ide/src/ai_switch_tests.rs — read
- crates/vr-ide/src/i18n/en.toml — read
- crates/vr-ide/src/i18n/vi.toml — read

## Checked
- Retry keeps the `Ensuring` phase, the target hold (`lock` moved back into the phase) and the old hold (`s.account_lock` untouched); `tries + 1 < restore::BUSY_TRIES` gives exactly one retry with the constant shared with restore. Second busy → the generic Err branch drops both holds and shows `team.switch_busy`.
- Guards: tab-gone and not-`Ensuring` early returns run before the match on every answer, so they apply to the retry's answer too. `ending()` treats Ensuring as busy, so no second switch can start during the retry. D90/D94 waits are other phases and untouched.
- Retry spawn failure: `check` Err → `ensured(.., Err(e), false)` re-enters with phase Ensuring{tries:1}, takes the generic Err branch, frees both holds, shows the thread-error notice. Correct.
- `poll` removes the answered entry before `finish`, so the retry pushed during `finish` is seen on a later pass; no double handling.
- cfg(test) seams: `seam_lock_wait`/`seam_set_lock_wait` and the capture in `check` are all `#[cfg(test)]`; release `check` is byte-for-byte the old behaviour.
- en/vi text present and parallel; test asserts both languages and no nested "Start Team" text.
- QC sufficiency: the tests drive limit → Ending → Ensuring → busy → retry → run with a real held exclusive flock and the fake claude process, and assert holds via `hold_exclusive`, argv (`--plugin-dir … --resume <ID>`), the log and the notices. For this S-size fix that is adequate; a separate QC run would add nothing the tests do not show.

## Findings

[minor] crates/vr-ide/src/i18n/en.toml:838 (and vi.toml:834) — notice hard-codes "second try" while the count lives in `BUSY_TRIES`
Scenario: someone raises `restore::BUSY_TRIES` to 3 → switch notice still says "after a second try". No user-visible effect today.
Fix: either word it without a count ("still removing old team copies after a retry") or add a short comment next to `BUSY_TRIES` that `team.switch_busy` names the count.

[minor] crates/vr-ide/src/ai/switch.rs:987 — the retry-thread spawn failure branch has no test
Scenario: the path is reasoned correct (re-enters the generic Err branch with busy=false), but nothing pins it. Low risk; same shape as the existing first-check spawn failure in `start`.
Fix: optional; acceptable to leave as is.

## Rule check T4c
| Rule | Status | Evidence checked |
|---|---|---|
| BASE (pack) | pass | diff limited to the T4c row's files; notes have progress, reuse table and `## Rule compliance`; red proofs listed (red.log, 2 mutations restored); guard and crate runs recorded with exit 0 |
| BASE-16 | pass | `BUSY_TRIES` and the lock-wait seam reused, no duplicate retry logic |
| BASE-50 | pass | reviewer added/edited nothing in the project tree |
| COST (pack) | pass | one targeted run, crate + guard via run-heavy per notes |
| AC-T3 | pass | `a_busy_team_copy_check_at_a_switch_is_retried_and_the_switch_completes` asserts team tab, `--plugin-dir`, `--resume <ID>` after the retry |
| USER-7 | pass | auto-switch flow driven end to end in unit tests with held lock and fake claude; holds and notices asserted |

APPROVED
