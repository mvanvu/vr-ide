# GF7 Gate fix (MPR, batch 2) — 3 failing lib tests on team/ws2b d1caaf9
Tree: .claude/worktrees/ws2b-int. USER-20: no cargo in this round; gate reruns.

## Progress
- read gate report + rerun.log panics
- root causes found: (1) InPr is stored before the push (test checked origin too early); (2) store Owner open resets Applying (AC-M9) so the start release never fires its notice; editing
- edited monitor_tests.rs, monitor.rs, orch_monitor.rs, orch_monitor_tests.rs; rustfmt --check clean; no cargo (USER-20)

## Failures — cause and fix
| # | Test | Code or test | Cause | Change |
|---|---|---|---|---|
| 1 | orch::runtime::monitor_tests::while_on_the_pr_lane_commits_an_accepted_text_proposal_to_its_run_branch (:1007, left None) | test | The fix-round-1 leader gate works: the test calls `set_leader(Some("lead-1"))` before waiting, and P-1 did reach `in PR` (the `until` passed). `mon_pr::commit` records `in PR` in the store write that comes before the push (`publish`; "nothing unrecorded is ever pushed"), so the test read origin while the lane thread was still pushing. The 20 ms poll always beats a git push, hence deterministic. | After `until(P-1 in PR)` the test waits until the run's `push` is no longer `Untried`, asserts `Pushed`, then checks origin `team-rules/1` and `main` as before. Stronger than before (push state asserted too); AC-M1/M5 assertions unchanged. |
| 2 | orch::runtime::monitor_tests::with_the_monitor_off_nothing_is_committed_and_an_interrupted_commit_waits_again (:1051, `[]`) | code + test | `MonitorStore::open` with Owner access resets every `approved`/`applying` to `waiting` and writes it (`reset_approvals`, orch/mon_store.rs:179 and :298, AC-M9, since P3 M1). The monitor opens its Owner store in `MonitorLoop::start` before `Ctx::run`, so the start-time `release_applying(&store, None)` that MPR-b added never found anything, and its "did not finish" notice could never fire: dead code, and the test asserted that notice. | monitor.rs: start-time release block removed (comment: the Owner open gives `applying` back, AC-M9); module doc says the same. `release_applying` stays for the lane's mid-run release (`Ctx::release`, `Some(id)`). Test keeps the state assertions (P-1 `waiting` before the store is handed out; P-1/P-2 untaken after ten ticks off; no run, empty `tried`, no `team-rules/1` on origin = AC-M3) and drops the notice assertion. The notice could only come back by changing mon_store.rs (not in my file list). |
| 3 | ui::tests::orch_monitor_tests::orch_monitor_a_proposal_in_pr_shows_its_pull_request_and_commit (:725) | code + test | (a) test: the AI panel is 40% of the screen (`ui/layout.rs` place_ai), 56 columns at 140 wide, so neither the row's commit nor the header's `Pull request: <43-char URL> · commits: 1` (70 chars, cut in the gate output too) nor the detail line could ever fit. (b) code: the row added the commit after the target path, the one part with no length bound, so any narrow panel cut the commit first. | ui/orch_monitor.rs `draw_item`: the commit (` · <short>`) now goes before the target path (`text · D1 · 0123456789ab · skills/…`). Test: the URL, branch and detail screens use 240x40 (panel 96, like the other wide tests in this file); a new 140x40 check asserts `text · D1 · 0123456789ab · `, so the narrow panel keeps the commit and cuts the path. No snapshot change: `sample()` holds no `in PR` row (`holding()` only runs for `in PR`). |

## Files touched
- crates/vr-ide/src/orch/runtime/monitor.rs (start release removed, module doc)
- crates/vr-ide/src/orch/runtime/monitor_tests.rs (failures 1 and 2; `PushState` import)
- crates/vr-ide/src/ui/orch_monitor.rs (row: commit before target path)
- crates/vr-ide/src/ui/tests/orch_monitor_tests.rs (widths, narrow-row check)
Not touched: orch/mon_pr.rs (lane code correct), ai/usage*, commands/terminal.rs, ui/welcome*.

## Commands
- `rustfmt --edition 2024 --check` on the 4 files: rc=0.
- No cargo (USER-20: the gate reruns).
- One experiment on monitor.rs: a perl narrowing of `release_applying` to `id: &str` damaged line 19 (regex alternation); restored from the copy qa-artifacts/GF7/monitor.rs.before-sig, `cmp` identical ("restored"); the narrowing was dropped (smaller diff).

unverified: tree not compiled since GF7 edits (a removed block, one import, a moved `if` block and test-only changes; `release_applying` keeps its signature and its caller `Ctx::release`).

## Tests for the gate
| Test | Proves |
|---|---|
| monitor_tests while_on_the_pr_lane_commits_an_accepted_text_proposal_to_its_run_branch | no leader → nothing taken; after set_leader → in PR, push settled `Pushed`, origin team-rules/1 has the edit, main unmoved, run `leader:lead-1`, taken once (AC-M1, AC-M5) |
| monitor_tests with_the_monitor_off_nothing_is_committed_and_an_interrupted_commit_waits_again | a left `applying` waits again at start (AC-M9); off: nothing claimed, committed or pushed over ten ticks (AC-M3) |
| orch_monitor_tests orch_monitor_a_proposal_in_pr_shows_its_pull_request_and_commit | row `in PR` + commit (wide and narrow panel), header PR / branch / local-only lines, closed run not named, detail PR + commit, PR gate log tail |
Related set: crates/vr-ide/src/orch/runtime/monitor_tests.rs, crates/vr-ide/src/ui/tests/orch_monitor_tests.rs (snapshots included), crates/vr-ide/src/ai/monitor_approve_tests.rs, crates/vr-ide/src/ai/monitor_tab_tests.rs.

## New states
None: the fix removes a start step and reorders a row; no thread, job or cached value added.

## Self-review (COST-31)
- Correctness: ok — removing the start release changes nothing at runtime (the Owner open already wrote `waiting`); the mid-run release path is untouched.
- Edge cases: ok — an `applying` that an unsettled legacy MR names was already reset by the store open before (existing AC-M9 behaviour; reconcile settles the MR record).
- Tests: ok — no assertion weakened except the notice the code could never produce; a push-state assertion added.
- Maintainability: ok — dead code and a misleading comment removed.
- Security / performance: n-a — no new input, no new I/O.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| wait helper / store lock in tests | monitor_tests.rs | reused `until`, `lock_within`, `state_of` |
| wide panel width | other orch_monitor_tests (240x40) | reused the file's 240x40 convention |

## Out of scope noticed
- The "did not finish" start notice MPR-b designed cannot exist while `MonitorStore::open` resets `applying` silently; if the user should be told, mon_store.rs would have to report which proposals the open reset (not in this round's files).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-10 | pass | mapped guard: deferred to GATE-WS2B rerun (USER-20: no cargo per task) |
| BASE-19 | pass | notes file created at start, progress lines per step |
| BASE-24 | pass | nothing staged or committed |
| BASE-38 | pass | rustfmt --edition 2024 --check on the 4 changed files only, rc=0 |
| BASE-51 | pass | monitor.rs copied to qa-artifacts/GF7 before the experiment, cmp identical after restore |
| COST-8 | pass | edits via Edit/perl only |
| COST-9 | pass | nothing left running; no background task started |
| COST-31 | pass | Self-review section above |
| USER-20 "batch mode: no cargo build/test/clippy; one cargo check" | pass | no cargo command at all this task (stricter than the batch rule); rustfmt --check only |
n-a: BASE-1, BASE-2, BASE-3, BASE-4, BASE-5, BASE-6, BASE-7, BASE-8, BASE-9, BASE-11, BASE-12, BASE-13, BASE-14, BASE-15, BASE-16, BASE-17, BASE-18, BASE-20, BASE-21, BASE-22, BASE-23, BASE-25, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-52, BASE-53, BASE-54, BASE-55 - not exercised by this fix-only round
n-a: COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-10, COST-11, COST-12, COST-13, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-39 - not exercised by this fix-only round
