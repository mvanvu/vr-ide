# Review FX-MPR (re-check of the Phase 5 correctness major, commit 753f7f7)

Verdict: APPROVED (1 minor finding, which was already there before the fix)

## Files read
- crates/vr-ide/src/orch/mon_pr.rs: read
- crates/vr-ide/src/orch/mon_pr_tests.rs: read
- crates/vr-ide/src/orch/runtime.rs: read
- crates/vr-ide/src/orch/runtime/monitor.rs: read
- crates/vr-ide/src/orch/runtime/monitor_tests.rs: read
- crates/vr-ide/src/orch/mon_model.rs: read (one doc line only)
- Callers and callees I followed: ai/restore.rs:459, ai/mod.rs:1981 and 2145, ai/switch.rs (ensured/promoted/promote_failed), mon_pr.rs validate_for_pr:725, commit:796-870, update:256

## Earlier finding: fixed
The fix has five parts:
- `run_key` now builds `team:<RunId>` (mon_pr.rs:168).
- `tick` sends the session id and `s.run` together, both read from the same leader tab (runtime.rs:1397-1413).
- The commit lane builds its key from `View.run` only, and returns before claiming anything while no run id is known (monitor.rs:670-673).
- `run_key_of`, used by approve, revert and the header, reads the same `View.run` (monitor.rs:784-787).
- `current()`, which looks up the open branch, gets that key.

I checked that the key survives each case:
- **/clear (auto-clear):** `s.run` is not touched; only the session id changes.
- **Account switch:** `ensured` sets `s.run` again from the pinned run, which is the same run.
- **Enter-restart:** `restart_checked` (ai/mod.rs:1981) uses the pinned run.
- **Restore:** restore.rs:459 takes the pinned run from the session file's `run` field.
- **Promote in place (D-WS2-6):** gets a new run of its own (Need::NewRun) and keeps it through the `--resume` restart. A failed promote clears `s.run`.

In every case where it should be the same team run, it is: one branch and one PR.

`adopt_legacy` (mon_pr.rs:184-222) is safe:
- **Right run:** it takes only the newest open run stored under `leader:<session>`, where the session id is the current one of the same tab that supplies the run id. It does nothing when the team run already has an open run, and it re-checks both conditions inside the store write.
- **No race with approve or revert:** it takes `WORK_LOCK` with `try_lock`. `validate_for_pr` and `commit` both hold that lock for their branch look-up, so the key cannot change during one. If a rename lands between the dialog's check and the Approve, `check_approval` re-checks against the base the commit actually builds on (mon_pr.rs:860-868): the commit is either correct or refused as stale. Nothing is committed on a base that was not checked.
- **No lost commits:** only the `run` string changes; the branch, head, commits, push state and URL stay. `revert` finds a commit through `holding(id)`, which does not depend on the key.

New test `a_new_leader_session_of_the_same_team_run_commits_onto_the_same_branch`: on the old code (session as key, `set_leader` taking one argument) the run after `lead-2` gets `Base::New`. P-2 edits P-1's text, so it is not in origin main and P-2 becomes `stale`. The assertion that P-2 is `InPr` fails, and so would the one-run assertion. It is a real red→green test; the change in `set_leader`'s signature is the only adaptation it needs.

## Findings

[minor] crates/vr-ide/src/orch/runtime/monitor.rs:784 — approve falls back to a separate key when no run id is known
Scenario: no team tab with a grant serves the repo (the leader tab is closed, or between `restart_in` removing the tab and the new run starting). The user presses `a` on a waiting text proposal. `run_key_of` returns `runtime:<epoch>`, so the commit opens a separate branch and PR, while the lane in the same state commits nothing. The old code did the same with the session id, so the fix did not cause this; it is the only place where approve and the lane can still use different keys.
Fix: while `View.run` is None, either refuse a D1 approve with a notice ("no team run is watched; open the leader tab"), or fall back to the newest open `team:` run in the store rather than a key tied to the runtime's start.

## Rule check FX-MPR
| Rule | Result | Evidence |
|---|---|---|
| AC-M1 (first proposal: branch pushed, PR opened, view shows URL and `in PR`) | pass | the updated `while_on_the_pr_lane_commits...` test keys the run as `team:<TEAM_RUN>`; first-commit path unchanged |
| AC-M2 (later proposals: same branch, no new PR) | pass | new monitor test: lead-1 then lead-2 with the same run gives 1 run, commits [P-1, P-2], parent check, no team-rules/2; mon_pr adoption test: 1 `pr create` |
| AC-M3 (no access: one push attempt; monitor off: nothing committed) | pass | `next_auto` and the switched-off paths are unchanged; the lane commits nothing without a run id |
| AC-M4 (`r` reverts on the PR branch; merged/closed opens a new one) | pass | `revert` finds the commit through `holding`, not the key; adoption skips closed runs (test `a_closed_or_already_replaced...`) |
| AC-M5 (no force push, no push to plugin_branch, no credentials) | pass | push code unchanged; the key holds only a random RunId |
| AC-M6..AC-M8 | n-o | not touched by this fix |
| AC-M9 (interrupted commit waits again; approval never stored) | pass | the release and Owner-open paths are unchanged; adoption changes only `PrRun.run` |
| D-WS2-8 (one branch per team run) | pass | key = RunId, which survives /clear, account switch, restart and restore (see above) |
| D-WS2-9 (access decided by code) | pass | unchanged |
| USER-13 (code decides) | pass | run identity comes from `RunId::fresh()` in team_start; no model input |
| USER-20 (no cargo in review) | pass | review done by reading only; the developer's one `cargo check` exited 0 (notes) |

## Re-check quick pass 1 (commit 0d459a0)

Verdict: APPROVED. The earlier minor (monitor.rs:784) is fixed; one new minor, which does not block approval.

- **No commit under an empty key.** `run_key` without a run id returns `NO_RUN` (`""`). `current()` refuses `NO_RUN` before any git call (mon_pr.rs:676-678). Both `validate_for_pr`, the check before the dialog (mon_pr.rs:725-740), and `commit` (mon_pr.rs:838) go through it, and they are the only two readers of the key. `job.run` is written into a new `PrRun` only at mon_pr.rs:960, after `current()` has accepted the key. `revert` never reads the key: it finds its run with `holding`. `adopt_legacy` returns early on an empty run, and the lane only uses the key once a run id is known (monitor.rs:667-670).
- **No second branch.** No key other than `team:<RunId>` can reach `Base::New`, so a team run gets a new branch only when its own run is closed or merged.
- **The proposal is not lost.** A refused commit gives `waiting` back through `refused()` and never marks the proposal `tried`, so the lane still commits it once the run id is known again. Test `without_a_known_team_run_an_approve_commits_nothing_and_the_proposal_waits` covers this, and it fails on the old code: `expect_err` fails because the runtime key was accepted.
- **Removing the epoch fallback breaks nothing.** The monitor runtime exists only with team settings (`start_monitor`). The lane never used the fallback (it always needed a leader). D2 override and code proposals never read the key, and `act()` still gets `Some(NO_RUN)`. `header_run` (ui/orch_monitor.rs:500) finds no open run for `""` (no `PrRun` can be stored with `""` any more) and falls back to the newest open run. The only behaviour lost is a D1 approve with no leader tab, which is now refused on purpose. `Shared.epoch` had no other reader; the taps still get the epoch through `Shared::new`.

[minor] crates/vr-ide/src/orch/mon_pr.rs:181: `NO_RUN_TEXT` is an English literal
Scenario: the UI language is vi, the leader tab is closed, and the user presses `a`. The notice shows the English sentence "no team leader tab is open, ..." inside the Vietnamese `mon_pr.not_committed` text. In the dialog-check path, `validate_for_pr` returns it as is.
Fix: add an en/vi key (e.g. `mon_pr.no_run`) and build the text with `i18n::t(lang, ...)` in `commit`. For the check path, pass `lang` into `validate_for_pr`, or map `NO_RUN` to the key at the call site in monitor_tab.rs:1152.

Rule check (quick pass 1): AC-M2 pass, AC-M3 pass, AC-M9 pass, D-WS2-8 pass, USER-13 pass, USER-20 pass (review done by reading only; the developer's one `cargo check` exited 0).

## Re-check quick pass 2 (commit 9b7df12)

Verdict: APPROVED. The i18n minor (mon_pr.rs:181) is fixed; no new findings.

- **Literal key.** `no_run()` builds the text with `i18n::tf(lang, "mon_pr.no_run", ...)`. The key is in both en.toml:1328 and vi.toml:1323, in the same `[mon_pr]` block as `reverted`, and both have the `{id}` placeholder.
- **Only the text changed.** The `NO_RUN` guard moved out of `current()` into its only two callers, `validate_for_pr` (mon_pr.rs:745) and `commit` (mon_pr.rs:819); `current()` has no other caller.
  - Both now refuse before `WORK_LOCK`, `open_work` and any git call. Before this commit they refused inside `current()`, after opening the clone: same result, less work.
  - `commit` still gives `waiting` back with one warning and does not mark the proposal `tried`.
  - The `open_work` failure notice of `validate_for_pr` now uses the user's `lang` instead of `Lang::En`; that also changes only the text.
  - `monitor_tab.rs:1152` passes the `lang` that `check` already had.
- **Tests.** The red→green test now compares the vi text from the check and the en text from `commit` against the key, and still checks `waiting`, no run recorded, not `tried`, then the lane commits it once the run id is known.

Rule check (quick pass 2): AC-M2 pass, AC-M3 pass, AC-M9 pass, D-WS2-8 pass, USER-13 pass, USER-20 pass (review done by reading only).
