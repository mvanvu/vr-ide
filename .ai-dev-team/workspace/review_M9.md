# Review M9: approve / reject / destination / remove-override (code + security)

Verdict: **CHANGES_REQUESTED M9** · runtime: pending gate (batch mode, read-only; no cargo run)
Diff: `ba71d34..92c38c3` (team/m9).

## Files read
- crates/vr-ide/src/ai/monitor_tab.rs: read
- crates/vr-ide/src/ai/monitor_approve_tests.rs: read
- crates/vr-ide/src/ui/orch_monitor.rs: read
- crates/vr-ide/src/commands/dialog.rs: read
- crates/vr-ide/src/commands/team.rs: read
- crates/vr-ide/src/place_table.rs: read
- crates/vr-ide/src/orch/runtime.rs: read
- crates/vr-ide/src/orch/mon_run.rs: read
- crates/vr-ide/src/i18n/en.toml, vi.toml: read (same 68 keys in both, no key removed)
- crates/vr-ide/src/ai/monitor_tab_tests.rs, ui/tests/orch_monitor_tests.rs: read
- Callees and contracts I followed: runtime/monitor.rs (`reconcile_at_start`, the step lock), mon_apply.rs (`open_work`, `apply_d1`, `reconcile`, `abandoned`, `run_gate`), vr-git-write work.rs (`with_checkout`, `remove_stale_checkouts`), mon_validate `check_approval`, mon_override `apply_d2/list/remove`, mon_task `create_task`, ui/dialog.rs ConfirmDialog keys

## Findings

[major / security medium] crates/vr-ide/src/ai/monitor_tab.rs:1498 — the D1 landing runs `reconcile_at_start` before every landing (AC-M9 says once, at runtime start)
- Data path: `apply_d1` (job thread) → `reconcile_at_start` → `mon_apply::reconcile` → `remove_stale_checkouts(<state>/team)` plus `fetch`, all inside `g.update(..)` with the runtime's store mutex held (runtime/monitor.rs:838-841).
- When it runs: `needed` is true whenever the store holds any abandoned MR record. One gate-failed or push-failed landing leaves such a record for good, so from then on every landing runs the reconcile.
- Problem (a), another vr-ide's gate: a second vr-ide orchestrating another repo shares the same state dir, the default work clone `<state>/team/work` and the scratch `<state>/team`. Our reconcile force-removes its `.vr-ide-gate-*` checkout while its gate runs.
  - If the removal lands between `checkout_into` and `symlink_metadata(tree/scripts/check-plugin.py)` in `run_gate` (mon_apply.rs), that gate reports "passed, no check ran". The other repo's landing then pushes a commit nobody checked.
  - Otherwise its gate fails for no reason.
- Problem (b), the UI thread blocks: the reconcile holds the store mutex during the fetch and the branch and worktree removals. During that time the UI thread blocks on `lock(&store)` for up to the git timeout in these cases:
  - `reject_confirmed` on a different proposal (only the same id is refused as busy, :1647);
  - `toggle` (:1783).
  
  The MCP tools that report findings wait the same way.
- Fix: drop this call. `mon_apply::apply_d1` already gets rid of abandoned commits through `Landing.left` / `drop_left`. For an MR record still in progress (Unsettled), choose one:
  - refuse the landing with a notice that a restart settles it; or
  - run a narrower settle that only touches `mrs.in_progress()`, fetches outside the store lock and never calls `remove_stale_checkouts`.
  
  A cross-process flock on the work clone, held by every landing and every reconcile, is the lasting fix. It is M7a scope, so the leader decides.

[major] crates/vr-ide/src/ai/monitor_tab.rs:766 — BASE-16: the MON-6 identifiers are computed a second time, and the copy already differs
- The runtime's copy (runtime/monitor.rs:596) uses the leader view's board. `monitor_tab::identifiers` uses every open board.
- Scenario: a proposal the scan accepted is checked again when the user presses `a`. A Files path on another feature's board matches, so the user sees "invalid on D1" for a proposal the scan accepted.
- Any identifier added later (AC-M7 lists the remote URL path, crate and package names) has to be added twice. Otherwise the approve-time check silently drifts from the scan.
- Fix: one `pub(crate) fn mon6_identifiers(repo, boards)` used by both callers.

[minor] crates/vr-ide/src/ai/monitor_tab.rs:1498-1506 — the reconcile notices that M9 now shows are English-only strings (runtime/monitor.rs:817, 823, 846, 851). They reach Vietnamese users in English, and "waits / unsettled" is posted as `info` instead of `warn`. Finding 1's fix removes this path; if a narrower settle stays, use i18n keys.

[minor] crates/vr-ide/src/ai/monitor_tab.rs:845-851 — the job thread is detached (its JoinHandle is dropped).
- On quit, a running landing is cut off.
- The gate's python runs in its own process group and is killed only by the waiting thread, so it outlives vr-ide for up to `CHECK_TIMEOUT` inside `<state>/team/.vr-ide-gate-*`.
- Fix: keep the handle in `Job`. On quit, wait for a bounded time or kill the gate group. At least state this in the module doc.

[minor] crates/vr-ide/src/ai/monitor_tab.rs:659-664 — the footer shows "a create task" for a code proposal even when `task_board` is None. Pressing `a` then runs a full fetch and check, only to warn `code_no_board`. Fix: show `hint_task` only when `app.orch.orchestrates(work dir)`, and refuse in `approve_key` before the check.

[minor] crates/vr-ide/src/ui/orch_monitor.rs:826 — `OVR-{n}` sits in a 5-wide ID column (`ID_W`). Entry numbers are never reused, so from OVR-10 on every id is truncated and the rows look the same. The remove dialog's title names the number, so nothing wrong gets removed. Fix: size the ID column to the longest id.

[minor] crates/vr-ide/src/ai/monitor_approve_tests.rs:716 — `act()` is tested only in a window with no runtime. Neither the `Role::Viewer` refusal nor the other-folder refusal has a test. SEC-M10 asks for a viewer test per entry point.

## Checked, no finding
- `UserApproval` is built in exactly one place: `approve_confirmed`, inside the store write.
- The binding holds. Before anything is approved, all of these are checked: state Waiting, the hash, the destination, the blobs, and the hash recomputed from the stored body.
- Esc gives `Cancelled` and no answer arm runs. A held Enter never chooses, and Cancel is selected first.
- Away mode is checked at the key, when the dialog opens and at the answer. The away answerer touches only claude's own screens.
- Each apply path calls `check_approval` again: `apply_d1`, `apply_d2`, and `create_task` through `check_binding`.
- A stale proposal can be approved again only after a new check.
- The destination switch re-validates and re-hashes, and runs as one job at a time.
- The reject reason is trimmed, capped at 500 characters and goes to `rejections`.
- `x` asks Remove / Cancel with Cancel selected, then removes under `mon_override`'s flock.
- A failed spawn puts the proposal back to Waiting.
- The tests use temp repos and a temp HOME through the git env; nothing goes into the process env. `settle` is bounded at 90 s.
- Snapshots: I read `draw_list` and it produces the same heading rows and selection row for findings-then-proposals data. The footer falls back to the old keys when `can_act` is false, and the extra header lines appear only while a job runs or the overrides cannot be read. The M8 snapshots should stay byte-identical; the gate confirms.
- The 4 files outside the row's list are justified: dialog routing (dialog.rs), the place entry for the new command (place_table.rs), a one-word re-export (runtime.rs) and a visibility change (mon_run.rs).

## Rule check M9
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | row files plus 4 justified routing / visibility files |
| BASE-2 | pass | published mon_* APIs called unchanged |
| BASE-3 | n-o | batch mode: red proofs wait for the gate; the tests do not compile on ba71d34 |
| BASE-4 | pass | check1/check2 output in the notes |
| BASE-6 | pass | English why-comments |
| BASE-9 | pass | `act()`: role, serves, published store; is_remote; away; place table LocalOnly |
| BASE-16 | fail | MON-6 identifiers duplicated (finding 2) |
| BASE-20 | pass | unused setter removed |
| BASE-23 | fail (minor) | no viewer / other-folder test (finding 7) |
| COST-39 | pass (tests) | every test waits for its job; production thread detached (finding 4) |
| REAL | n-o | no render in batch mode; qc sheets pending |
| AC-M9 | fail | approval binding correct; reconcile now also runs per landing (finding 1) |
| AC-M10 | pass (static) | D1 landing via `mon_apply::apply_d1`, phases upserted, outcome mapped |
| AC-M11 | pass (static) | reason stored, capped, in `rejections` → digest (test 5) |
| AC-M12 | pass (static) | switch re-validates and re-hashes; D2 append; list and remove in the view |
| SEC-M4 | pass (static) | one constructor call, never stored or serialized, hash / blob binding re-checked at apply |
| SEC-M10 | pass (static) | writers only through the runtime's Owner store; viewer branch untested |
| USER-2 | n-o | no mockup involved |
| USER-5 | pass | no new global key; view-local a/r/d/x |
| USER-9/12 | pass | away refused at the key, the dialog and the answer (test 8) |
| USER-13 | pass | base, states, MR number, task board, away decided by code |

## Re-check (fix round 1, 92c38c3..83a7deb, D201)
Verdict: **APPROVED M9** · runtime: pending gate (read-only; no cargo run). Per D203 I did not look at the away-mode refusals.

### Files read
I read every file changed in this round: ai/monitor_tab.rs, ai/mod.rs, ai/monitor_approve_tests.rs, orch/mon_apply.rs, orch/runtime.rs, orch/runtime/monitor.rs, ui/orch_monitor.rs, ui/tests/orch_monitor_tests.rs, i18n en/vi (the same 3 keys in both).

### Earlier findings
1. Per-landing reconcile: **fixed.**
   - `apply_d1` no longer calls `reconcile_at_start`. The only caller left is the runtime start (runtime/monitor.rs:416), so the Monitor neither fetches under the store lock nor calls `remove_stale_checkouts`.
   - Abandoned commits are still dropped through `Landing.left`.
   - A D1 approve is refused in the same store write as the approval in two cases:
     - an MR record is still in progress (`landing_unsettled`, warn level);
     - another D1 proposal is `applying`.
   
   This matches D201 and AC-M9 ("once at start"). Test F1 proves another vr-ide's gate folder survives a landing, and F2 proves the refusal.
2. BASE-16 identifiers: **fixed.** There is now one `mon6_identifiers(repo, board)`. The scan's `Ctx::identifiers` and the approve path's `Orchestrator::monitor_identifiers()` both read the leader view's board, and the view's own copy is deleted. F3 checks the shared behaviour and has a grep guard.
3. English reconcile notices: **fixed.** That path is gone, and the one new notice is translated.
4. Detached thread: **fixed.**
   - `Job` keeps the JoinHandle and a cancel flag. `ai::shutdown` (the quit path) sets the flag and waits up to 5 s.
   - `PluginCheck` polls the flag every 50 ms and kills the process group. A flag set before python starts is seen on the first poll.
   - The deadline behaviour is unchanged.
5. Code hint with no board: **fixed.** The footer shows `hint_code`, and `a` refuses before any fetch (F5). `has_task_board` does no IO per frame.
6. ID column: **fixed.** The column is as wide as the longest id, within 5..16. The snapshot data (`sample()`, ids of 3 characters) still gets 5, so the M8 snapshots are unchanged. The hostile-text test only checks that the text is contained, so the wider column does not affect it. F7 covers OVR-10 and OVR-11.
7. Viewer / other-folder test: **added** (F6).

### New in this round
- [minor] monitor_approve_tests.rs, F4 `…quit_stops_the_check_and_joins_the_landing`: the landing must finish within `QUIT_WAIT` (5 s) after the cancel. That covers the 2 s wait for the child, the `git worktree remove`, the branch delete and the store write. On a heavily loaded gate machine this test can flake. Watch it at the gate; the fix would be a test-only longer wait or a bound passed in.

No blocker or major.

### Rule check M9 (rows changed)
| Rule | Status | Evidence |
|---|---|---|
| BASE-16 | pass | one `mon6_identifiers` (runtime/monitor.rs), used by the scan and the approve path |
| BASE-23 | pass | F6 covers the viewer and other-folder `act()` paths |
| COST-39 | pass | job joined at quit within QUIT_WAIT; the gate is cancelled |
| AC-M9 | pass (static) | reconcile only at runtime start; unsettled → refused with a notice (F1, F2) |
| SEC-M10 | pass (static) | viewer / other-folder refusals tested (F6) |
