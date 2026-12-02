# Review FL7 (cf05fbc, team/fl7)

Verdict: APPROVED

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
- crates/vr-ide/src/ai/team_start.rs: read. The only hunk is in `finish_first`, which is `#[cfg(test)]`; it changes `recv_timeout` from 10 s to 120 s and adds a comment. Confirmed no non-test code changed.
- crates/vr-ide/src/ai_switch_tests.rs: read
- crates/vr-ide/src/git_tests.rs: read
- crates/vr-ide/src/ssh_tests.rs: read

## Per-test judgement
- `sec_s4`: root cause is shown (815 ms on a loaded machine against a 200 ms bound). The test still proves its name, because the `f.log()` empty assertion and the 50/11 title counts remain. `WAIT` as a hang detector matches the earlier sec_s11 precedent.
- `closing_a_team_tab_during_its_busy_retry_starts_nothing`: root cause is shown and proven. The 1 ms red run reproduces the exact original `None` / `Some(1)` signature. The test body is unchanged, so it still proves its name. The 120 s timeout only matters when the check really hangs.
- `git_never_runs_on_the_ui_thread`: the marker design is sound. A git call made on the UI thread would block 30 s and touch the marker before the tick returned, so the marker would exist at the assert. A call made on a worker leaves no marker within the test window. red-2 shows a non-sleeping shim fails the new assertion. No wall clock is read.
- `three_switches_in_thirty_minutes_then_notice_only`: `switched_late` is the existing helper for the same race and fits it. The evidence is the failing log only, with no red proof, which the notes admit.
- `a_limit_during_the_back_off_is_kept_and_written_after`: `until_ticking` keeps the lock held until the back-off is seen, so the test still checks what its name says. Same evidence caveat as above.

## Findings
- minor, non-blocking, `git_tests.rs` (`git_never_runs_on_the_ui_thread`): the marker is also touched by a legitimate worker once 30 s pass. If a test run were stretched past 30 s (machine overload), a worker could touch the marker and the assertion would fail with no UI-thread git call. A very slow machine is needed, so I left it as a note. A larger sleep or a worker-only marker path would remove it.
- minor, non-blocking: the two extra switch fixes have no red proof. The notes say so and I did not ask for one.

I ran no tests; I relied on the developer's logs (10/10 module runs, full lib 2737 passed).

## Rule check FL7
| Rule | Result |
|---|---|
| Only test code changed (`finish_first` is `cfg(test)`) | pass |
| Each fix names a root cause | pass |
| Red proofs for the three main fixes | pass |
| No test weakened to always-pass | pass |
| No AI attribution / English only | pass |
