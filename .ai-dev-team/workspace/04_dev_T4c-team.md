# T4c A team tab's automatic switch retries a Busy copy check (fix, fe)
Worktree: .claude/worktrees/team-t4c (branch team-t4c from master 1e260a8).

## Progress
- Read: board row T4c, finding minor 2, switch.rs ensured/start, team_start.rs check/finish, restore.rs reopened (BUSY_TRIES), team.rs lock seam, ai_switch_tests.rs team section (T4b tests).
- Code: switch.rs ensured busy retry (Ensuring.tries, BUSY_TRIES reused from restore.rs), team_start passes busy, test-only lock-wait seam carried to the check thread, i18n team.switch_busy en/vi; 3 tests added in ai_switch_tests.rs.
- Red proofs: qa-artifacts/T4c-team/red.sh → red.log (2 mutations, both RESTORED). Related run ai_switch ai_team: 108 passed (related.log). rustfmt on my two files. Whole crate + guard started in the background (crate.log, guard.log).
- Whole crate exit 0. Guard run 1 failed on clippy::cloned_ref_to_slice_refs in my new test (ai_switch_tests.rs:3458) → fixed with std::slice::from_ref; the 3 new tests rerun ok; guard run 2 exit 0.

## Files changed
- crates/vr-ide/src/ai/switch.rs: `Phase::Ensuring` gains `tries`; `ensured(.., busy)` re-runs `team_start::check` once on a busy answer, keeping the Ensuring phase, the target's hold (`lock`) and the old account's hold (`s.account_lock`); a second busy answer fails with the new `team.switch_busy` notice and drops both holds. Other check errors are unchanged. `SwitchState::ensure_tries()` (test-only accessor).
- crates/vr-ide/src/ai/team_start.rs: `finish` passes `busy` to `switch::ensured`; `check` carries the test-only lock-wait seam onto its thread (`#[cfg(test)]` only, so release builds are unchanged).
- crates/vr-ide/src/ai/team.rs: test-only re-export `seam_lock_wait` / `seam_set_lock_wait`.
- crates/vr-ide/src/ai/restore.rs: `BUSY_TRIES` is now `pub(crate)` and reused by the switch (same two tries as restore).
- crates/vr-ide/src/i18n/en.toml, vi.toml: `team.switch_busy` ("AI: switch to {target} failed: another vr-ide was still removing old team copies after a second try; the conversation is stopped" / "AI: chuyển sang {target} thất bại: …; cuộc trò chuyện đã dừng").
- crates/vr-ide/src/ai_switch_tests.rs: 3 tests + helpers (`team_cleanup`, `team_switch_waits`, `switch_notices`, `unlock`); the existing late-answer test calls `ensured(.., false)`.

## Tests added
- a_busy_team_copy_check_at_a_switch_is_retried_and_the_switch_completes: exclusive TeamLock held, 50 ms seam → first busy retries (tries 1, both holds still held, no notice); lock released → switch completes on personal with `--plugin-dir … --base|--resume|<ID>|`, team tab, log [start work, got work limit, start personal].
- a_second_busy_answer_fails_the_team_switch_with_a_switch_notice_and_frees_both_holds (en + vi): exactly one notice == team.switch_busy, no "Start Team"/"Khởi động nhóm" text, switch over, team_start empty, both holds free, nothing started.
- closing_a_team_tab_during_its_busy_retry_starts_nothing: tab closed while the retry waits → nothing starts, both holds and the team lock free.
- The "another phase took over" guard is the unchanged early return in `ensured` (covered by a_late_switch_answer_leaves_a_switch_in_another_phase_alone); the retry puts the phase back only after that guard passes.

## Commands (trimmed)
- red: qa-artifacts/T4c-team/red.sh → red.log: mutation "no busy retry" → 3 FAILED, RESTORED; mutation "old nested notice" → second-busy test FAILED, RESTORED (cmp ok).
- related: `cargo test -p vr-ide --lib -- ai_switch ai_team` → `test result: ok. 108 passed; 0 failed; ... 1564 filtered out; finished in 5.51s` (related.log)
- crate: `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide` → lib `1665 passed; 0 failed; 7 ignored`; desktop_cli 3, login_helper 4, remote_guard 7, statusline_helper 4, team_content 3 ok; `crate exit=0` (crate.log). (Run before the one-line clippy change to an assertion in a new test; those 3 tests rerun ok after it.)
- guard: `$TEAM_BIN/run-heavy.sh bash -c "cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings"` → `Finished dev profile ... in 14.61s` / `guard exit=0` (guard.log)

## New states (round 1)
- Ensuring with tries=1 (the retry): quit → team_start dropped, worker's send fails, lock dropped (as T4b); tab closed → answer finds no tab, nothing starts (test); another phase → unchanged guard; check() fails to spawn the retry thread → ensured(Err, busy=false) fails the switch with both holds dropped; a hung retry → same as any waiting check (no timeout, as T4a/T4b).

## Out of scope
- Non-busy check errors at a switch still read "AI: switch to X failed: AI: Start Team: …; nothing was started" (nested); left as is (finding was about Busy).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| retry count for busy | restore.rs BUSY_TRIES | reused (made pub(crate)) |
| short lock wait in tests | team_tests.rs seam::lock_wait | reused, carried onto the check thread |
| exclusive team lock in a test | closing_a_team_tab_while_its_switch_check_waits_starts_nothing | same flock pattern, as helper `team_cleanup` |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE (pack) | pass | scope = T4c row only; notes from the start with progress lines (BASE-19); red proofs from copies with cp+cmp, RESTORED ×2 (BASE-51, red.log); rustfmt only on switch.rs and ai_switch_tests.rs (BASE-38); guard exactly as given (BASE-25); long run in background, no wait loop (BASE-14); stopped nothing, no pkill, pid 3409833 untouched (BASE-15); no sub-agents (BASE-18); no installs (BASE-17); reuse table (BASE-16); assets/team untouched; no staging/commits |
| BASE-54 | pass | scratch only in qa-artifacts/T4c-team/; builds in the worktree's own target; tests use tempdirs |
| COST (pack) | pass | related run direct (108 tests); crate once + guard via run-heavy (guard rerun once after a lint fix); no python heredocs (COST-8); nothing written to $TEAM_TOOLS (COST-13); nothing left running (COST-9) |
| AC-T3 | pass | the team tab stays a team tab across a switch after a busy retry: --plugin-dir and --resume <id> (a_busy_team_copy_check_at_a_switch_is_retried_and_the_switch_completes) |
| USER-7 | pass | the auto-switch path (limit → Ending → Ensuring → retry → run) is driven end to end with a real fake claude process in the test; a pty replay was not run for this minor change (the flow is the T4b replay path plus one retry) |
