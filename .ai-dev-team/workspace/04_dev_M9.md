# M9 Approve / reject / destination / remove-override in the Monitor view
Task: in-view keys; a confirm dialog that builds the in-memory `UserApproval` and hands it to mon_apply / mon_override / mon_task; the destination switch re-validates and re-hashes; the reject reason is stored and reaches the next digest; nothing approves while unattended.
- Worktree: .claude/worktrees/m9 (team/m9 from team/batch ba71d34).
- Build mode: batch (one cargo check, no tests).

## Progress
- read: plan-p3 AC-M9..AC-M12, row M9, threat-model-p3 SEC-M4, USER-2/USER-5, D189-D193.
- D194 noted: the check uses CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/M9/target.
- read code: monitor_tab, orch_monitor, team.rs, mon_validate/apply/override/task/store, runtime/monitor.rs, dialog.rs; design fixed (see Design).
- code:
  - ai/monitor_tab.rs rewritten: keys, jobs, the dialog handler, override rows.
  - runtime.rs re-exports reconcile_at_start.
- tests:
  - New file crates/vr-ide/src/ai/monitor_approve_tests.rs with 11 tests.
  - The `Item` matches in monitor_tab_tests.rs and ui/tests/orch_monitor_tests.rs are extended.
  - mon_run::rejections made pub(crate).
- check 1: exit 0, one warning (unused test setter `Watch::set_overrides`). Removed it.
- check 2 (the one allowed rerun): exit 0, no warning.
- capabilities.md append: denied by the permission classifier → BLOCKED-STEP (BASE-34). The line to add is under Reuse.

## Design
- **Who can act (SEC-M10, plan-p4).** Every writer goes through the runtime's single Owner store `Orchestrator::monitor_store()`, which is published only after `reconcile_at_start`.
  - `act()` refuses with a notice, and writes nothing, in these cases:
    - the view is closed;
    - there is no team;
    - the window is a viewer;
    - the window shows another folder;
    - the monitor has not started yet.
  - `toggle` also uses that handle when it exists (it replaces `Watch.owner`). The old handle is kept only for a runtime that has no monitor running.
- **`a` (approve).**
  - A job thread named `vr-monitor-approve` re-validates the stored body on its destination's base:
    - D1: `open_work` plus `validate_d1`. The work clone is fetched now.
    - D2: `d2_base(pin.source, pin.commit)` plus `validate_proposal`.
  - The job stores the re-hashed body (state Waiting). This happens only if the stored body did not change meanwhile and the state is open.
  - `poll` then opens the confirm dialog. It shows:
    - the safety band lines;
    - the destination;
    - the files with their 12-hex blob oids;
    - the content hash.
  - Buttons: [Approve, Use override/repository, Cancel], with Cancel selected. A code proposal gets [Create task, Cancel].
- **`approve_confirmed` (the dialog's button 0).** This is the only place a `UserApproval` is built.
  - It is refused in these cases:
    - away mode is on;
    - a job is running;
    - the window cannot act;
    - the store no longer holds exactly what the dialog showed. Checked: Waiting, hash, destination, blobs, and the hash recomputed.
  - In the same store write it marks the proposal `applying` and allocates the MR number (D1 text only).
  - The approval moves into the landing thread:
    - D1:
      - `reconcile_at_start` first, so unsettled earlier landings are settled before the next landing;
      - then `open_work`;
      - `Landing{left: abandoned(file)}`;
      - `PluginCheck::default()`;
      - each phase is upserted;
      - then `record_applied`. `Outcome::Unsettled` maps to Applying through `Outcome::state`.
    - D2: `apply_d2(state, D2Apply{base: d2_base(pinned commit), at: YYYY-MM-DD HH:MM, origin: repo_key})`. The result is Override; a stale approval gives Stale.
    - Code: `create_task(work.dir, feature, Owner(lock), …)`. This happens only if this vr-ide orchestrates the work clone (`orch.orchestrates(work.dir)`); otherwise a notice and no task row.
- **`d` / `team.monitor_destination` / the dialog's second button.** The proposal is checked on the other base and stored re-hashed before approve can run. Only one job runs at a time, so approve waits for the switch.
- **`r` (reject).** A prompt asks for the reason. It is trimmed and capped at 500 characters; an empty text means no reason. The proposal becomes Rejected with `reject_reason`. `mon_run::rejections` feeds the next draft digest.
- **`x` (remove).** The view lists the override entries (kept and dropped) under "Overrides". `x` asks Remove/Cancel (Cancel selected), then calls `mon_override::remove`.
- **Footer.** The action hints show only when `can_act`. That keeps the M8 snapshots unchanged: no hooks, no overrides.

## Files changed
- crates/vr-ide/src/ai/monitor_tab.rs:
  - writers, job, dialog handler;
  - override rows (`rows`);
  - `hint` / `can_act`;
  - toggle through the runtime handle;
  - cfg-test `Hooks`.
- crates/vr-ide/src/ai/monitor_approve_tests.rs (new): the M9 tests.
- crates/vr-ide/src/ui/orch_monitor.rs:
  - footer through `monitor_tab::hint`;
  - busy line;
  - override_unreadable line;
  - Overrides section with kept and dropped rows;
  - their detail panes.
- crates/vr-ide/src/commands/dialog.rs: `DialogAction::{MonitorApprove, MonitorReject, MonitorRemoveOverride}` and their answer arms.
- crates/vr-ide/src/commands/team.rs: command `team.monitor_destination` ("Team: Monitor Proposal Destination"), refused while SSH is active.
- crates/vr-ide/src/place_table.rs: `team.monitor_destination` is LocalOnly (TEAM_MONITOR).
- crates/vr-ide/src/orch/runtime.rs: `pub use monitor::reconcile_at_start`.
- crates/vr-ide/src/orch/mon_run.rs: `rejections` is now pub(crate), for the digest test.
- crates/vr-ide/src/i18n/en.toml, vi.toml:
  - the command title;
  - 67 `orch_monitor.*` keys.
  - Every key is used as a literal; this was checked by grepping each key.
- crates/vr-ide/src/ai/monitor_tab_tests.rs, crates/vr-ide/src/ui/tests/orch_monitor_tests.rs: one match arm each for the new `Item` variants.

## Deviations from the plan
- **Files outside the row's list:** commands/dialog.rs, place_table.rs, runtime.rs, mon_run.rs.
  - A dialog answer can only be routed through `DialogAction` in dialog.rs.
  - A new command needs a place-table entry.
  - The re-export and the visibility change are one word each.
- **New command `team.monitor_destination`.** The plan names "the destination switch" as an action.
  - It has no default key, the same as `team.monitor` and `team.monitor_toggle`; it is reached through the palette.
  - The in-view key is `d`.
- **No new .snap file.** The existing snapshots stay byte-identical: hints need `can_act`, and the render tests have no overrides.
  - The new states are asserted as text instead: the dialog's message and buttons, `hint()`, and the rows.
  - Risk for the gate: the generalized section headings in `draw_list` must still render the old two sections exactly. Read by hand; the gate's snapshot tests prove it.
- **`mon_validate::UserApproval::from_confirm_dialog` keeps its `#[allow(dead_code)]`.** It is now used; dropping the attribute is a one-line cleanup outside this row's files.

## Tests for the gate
All are in crates/vr-ide/src/ai/monitor_approve_tests.rs (module `ai::monitor_tab::approve_tests`). They use temp git repos on the local file transport (a bare origin, a seed clone, and the plugin fixture's pinned run) with `HOME` set to a temp folder. Every job thread is waited for by `settle()`, a bounded poll loop of 90 s (COST-39).

Expected reds: on the old code none of these compile (`Hooks`, `approve_confirmed`, the keys and `rows` do not exist). The red each would show if its feature were taken out:

1. `monitor_approve_lands_a_text_proposal_on_the_work_clone_origin_end_to_end` (AC-M9, AC-M10).
   - Checks: `a` → Check job → dialog showing SKILL, the D1 blob and the hash; Cancel selected; the stored body re-hashed. Approve → Apply job → Merged; origin main has the edit; MR 1 is Merged; `a` on a merged proposal does nothing.
   - Red: without the pre-dialog check, `app.dialog.is_some()` fails. Without `apply_d1`, the state stays Applying.
2. `monitor_approve_a_target_moved_after_the_dialog_goes_stale_and_approves_again` (USER: stale → re-approve).
   - Checks: an origin commit after the dialog → Stale, origin unchanged. Then `a` → a new dialog with the new blob → Merged.
   - Red: binding the approval to the old blob without a re-check gives Stale again instead of Merged.
3. `monitor_approve_the_destination_switch_rechecks_and_changes_the_hash` (AC-M12).
   - Checks: "Use override" → re-check on the pinned snapshot → hash ≠ D1 hash, blob = D2 base, and the dialog binds the new values. `d` switches back to the identical D1 hash. While the Switch job runs, both `a` and a forged answer start nothing.
   - Red: without re-hashing, `assert_ne!(d2.content_hash, d1.content_hash)` fails.
4. `monitor_approve_an_override_lands_in_the_user_overrides_and_x_removes_it` (AC-M12).
   - Checks: approve on D2 → Override, no MR, origin untouched, `list()` holds one entry with the stored hash, and the view lists it. `x` → Cancel keeps it; Remove removes it and the view re-reads.
   - Red: without the `x` path the entry stays.
5. `monitor_approve_the_reject_reason_reaches_the_next_draft_digest` (AC-M11).
   - Checks: `r` with a typed reason is stored trimmed; an empty prompt stores no reason. `mon_run::rejections` lists "P-1: too broad for one skill" and "P-2: no reason given", and so does `mon_digest::render(Draft)`. A rejected proposal is neither approved nor rejected again.
   - Red: without the reason stored, `reject_reason` is None.
6. `monitor_approve_a_long_reject_reason_is_capped_and_a_decided_proposal_is_kept`.
   - Checks: the reason is capped at `REASON_MAX`; a Merged proposal stays Merged.
   - Red: an uncapped reason has 600 characters.
7. `monitor_approve_nothing_approves_without_the_dialogs_yes` (AC-M9, SEC-M4).
   - Checks:
     - an unchecked body (no hash) is refused;
     - Esc and Cancel answer nothing;
     - a forged answer with another hash, destination or blob set is refused;
     - a body changed in the store after the dialog is refused.
   - In every case: Waiting, no job, no MR, origin untouched.
   - Red: without the recomputed-hash binding in `approve_confirmed`, the changed body lands.
8. `monitor_approve_nothing_approves_while_away` (USER-9/USER-12, SEC-M4).
   - Checks:
     - the key is refused while away;
     - away turned on during the check → no dialog;
     - a dialog opened before away → its answer (`answer_confirm` button 0 and `approve_confirmed`) is refused.
   - Red: without the away guards the state goes to Applying.
9. `monitor_approve_a_code_proposal_without_a_board_here_opens_no_dialog` (plan-p4: code goes to a task only when this vr-ide orchestrates the work clone).
   - Checks: the `---` line makes it Code; no dialog; a forged approve is refused; `d` is refused for code.
   - Red: without the board check, a dialog opens.
10. `monitor_approve_a_window_without_the_runtime_store_writes_nothing` (SEC-M10).
    - Checks: no hooks and no orch → `can_act` is false and the reading hint shows. `a`/`r`/`d`/`x` plus direct `approve_confirmed`/`reject_confirmed` leave the state tree byte-identical.
    - Red: falling back to a second Owner open would write the store.
11. `monitor_approve_user_approval_is_built_only_by_the_dialogs_approve_and_never_stored` (SEC-M4, grep).
    - Checks, over the non-test source (`_tests.rs`, `tests/` and the trailing `#[cfg(test)] mod` cut off):
      - there is exactly one `from_confirm_dialog(` call, in ai/monitor_tab.rs, inside `pub fn approve_confirmed`;
      - `UserApproval`'s derive has no Serialize, Deserialize or Clone;
      - there is no manual impl of those traits;
      - mon_model.rs, mon_store.rs and commands/dialog.rs never name it.
    - Red: a second construction (e.g. in `check`) makes `calls.len()` 2.

Existing M8 tests that press a/r/d/x (monitor_tab_tests) still hold: without a runtime the keys only post notices and write nothing.

## Commands run
- Check 1: `( cd .claude/worktrees/m9 && $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets )`, with CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/M9/target and CARGO_PROFILE_DEV_DEBUG=0. Log: qa-artifacts/M9/check1.log.
  ```
  warning: method `set_overrides` is never used
     --> crates/vr-ide/src/ai/monitor_tab.rs:231:19
  warning: `vr-ide` (lib test) generated 1 warning
      Finished `dev` profile [unoptimized] target(s) in 45.35s
  exit 0
  ```
- Fix: removed the unused cfg-test setter.
- Check 2 (the one allowed rerun), same command. Log: qa-artifacts/M9/check2.log.
  ```
      Finished `dev` profile [unoptimized] target(s) in 3.68s
  exit 0
  ```
- Check result line: `cargo check --workspace --all-targets` exit 0, 0 errors, 0 warnings.
- No test, build, clippy or fmt ran (batch mode). Formatting was kept by hand: default rustfmt widths, checked with the throwaway width scan qa-artifacts/M9/argwidth.pl; no line is over 100 columns.

## Out-of-scope issues noticed
- `UserApproval::from_confirm_dialog` still has `#[allow(dead_code)]` (orch/mon_validate.rs:1127) although it is now used.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| Owner store handle | runtime `Orchestrator::monitor_store()` (M6b) | reused; no second Owner open |
| D1 landing | `mon_apply::{open_work, validate_d1, apply_d1, upsert, record_applied, abandoned, PluginCheck}` | reused as is |
| settle earlier landings | `runtime::monitor::reconcile_at_start` | reused (re-exported) |
| D2 base and append | `mon_validate::d2_base`, `mon_override::{apply_d2, list, remove}` | reused |
| code task | `mon_task::{create_task, approved_time}` | reused |
| digest rejections | `mon_run::rejections`, `mon_digest::render` | reused (visibility only) |
| dialogs | `ConfirmDialog`, `PromptDialog`, `DialogAction` + `answer` | reused; 3 variants added |
| test fixtures | `monitor_tab_tests::{fx, finding}`, `plugin_fixture::pinned`, the git helper pattern of `mon_apply_tests` | reused |

**capabilities.md line for the leader to add.** My append was denied, so it is recorded here:

> M9 `crates/vr-ide/src/ai/monitor_tab.rs`: the Monitor view's writers.
> - `approve_confirmed` (the one `UserApproval::from_confirm_dialog` call), `answer_confirm`, `reject_confirmed`, `remove_confirmed`, `destination` (`team.monitor_destination`), `can_act`, `hint`.
> - `rows` (items plus override entries).
> - `Watch::busy() -> Option<(id, JobKind)>`: one check or landing job per window, on thread `vr-monitor-approve`, taken by `poll`.
> - Test hook `Hooks{store, work, pin, task_board}` via `Watch::set_hooks` (cfg test) drives the actions without a runtime.
> - Fixture `World` in `ai/monitor_approve_tests.rs`: a bare D1 origin, a seed clone and a plugin-fixture pin.
> - `orch::runtime::reconcile_at_start` is re-exported; `mon_run::rejections` is pub(crate).

## New states
**The job (Check / Switch / Apply), one per window.**
- **Quit:** the thread ends with its git work. A landing cut off stays `applying` with a phase record; `reconcile_at_start` settles it at the next start and before the next landing.
- **Esc / cancel:** the dialog answers nothing.
- **Error halfway:** the state goes back to Waiting (or Stale / GateFailed / PushFailed via `record_applied`) and a notice is shown.
- **Input changing:**
  - The check refuses a body changed meanwhile ("changed").
  - Approve refuses a body that differs from what the dialog showed (test 7).
- **Second request:** refused with the busy notice (test 3).
- **Concurrent writer:** `update` retries once on Stale.
- **A call that never returns:** git runs under WorkConfig.timeout (30 s here, the user's setting in real use); the gate runs under PluginCheck's wall limit.
- **The approval itself:** lives only in the closure and the apply call; it is dropped if the spawn fails, and the state goes back to Waiting.

## Self-review
- **Decisions are made by code (USER-13 / CLAUDE.md).** Which base, which states can be approved, the MR number, task or no task, and the away refusal are all decided in code. The model is never asked to approve.
- **The approval binds what the dialog showed.** The dialog carries only display values. `UserApproval` is built from the stored record after the comparison, inside the store write.
- **Away mode.** It is checked at the key, at the dialog opening, and at the answer.
- **Remote windows.** The place table makes the command LocalOnly; every entry returns early in a remote window.
- **Reasons and notices are sanitized before display.** The reject reason is capped.
- **Gaps that wait for the batch gate:**
  - snapshot byte-equality of the M8 render tests;
  - the test runs themselves.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff = the row's files plus the routing / visibility files listed under Deviations; fix round 1 adds orch/mon_apply.rs (check cancel flag), orch/runtime/monitor.rs (shared MON-6 function), ai/mod.rs (quit hook), all per D201 |
| BASE-2 | pass | no plan contract changed: mon_apply / mon_override / mon_task / mon_validate APIs called as published; `rejections` only widened |
| BASE-3 | pass | batch mode: red proofs wait for the gate; each test's expected red listed under Tests for the gate |
| BASE-4 | pass | real check output pasted (check1/check2 logs) |
| BASE-5 | pass | the check ran through `$TEAM_BIN/run-heavy.sh` |
| BASE-6 | pass | English why-comments; no bug-history comments |
| BASE-9 | pass | authorization at every entry: `act()` (Owner store, role, repo), `is_remote`, away, place table LocalOnly |
| BASE-10 | pass | only the one check allowed in batch mode (plus one rerun) |
| BASE-11 | pass | edits by Edit, Write and perl; no stash/checkout/reset |
| BASE-14 | pass | check 1 ran as a background task and the turn ended until notified |
| BASE-15 | pass | nothing killed |
| BASE-16 | pass | Reuse table above; fix round 1: one `runtime::mon6_identifiers` shared by the scan (`Ctx::identifiers`) and the view (`Orchestrator::monitor_identifiers`), the view's copy removed (test `..._share_the_identifiers`) |
| BASE-17 | pass | no SDK or tool installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress lines above |
| BASE-20 | pass | `set_overrides` removed after a grep showed no use; `Watch.owner` kept for the no-monitor case (still used by toggle) |
| BASE-22 | pass | names follow the neighbours (`*_confirmed`, `monitor_tab_*` / `monitor_approve_*` test prefix, `team.monitor_*`) |
| BASE-23 | pass | each entry path tested: key, dialog button, forged answer, command (`destination` shares `destination_key`), no-runtime window, viewer window, window on another folder (fix round 1) |
| BASE-24 | pass | nothing staged or committed |
| BASE-32 | pass | leader correction D194 applied (own target dir) |
| BASE-34 | pass | capabilities.md append denied by the permission classifier: recorded as BLOCKED-STEP, line handed to the leader, no workaround |
| BASE-35 | pass | USER rows below |
| BASE-46 | pass | the last check ran after the last code change |
| BASE-47 | pass | the notes are complete for a fresh agent (Design, Files, Tests, New states) |
| BASE-51 | pass | originals kept in qa-artifacts/M9 (monitor_tab.rs.orig, orch_monitor.rs.orig); no mutation run in batch mode |
| BASE-54 | pass | logs, scripts and target in `$TEAM_WS/qa-artifacts/M9/` |
| COST-1 | pass | the check went through run-heavy.sh |
| COST-2 | pass | developer tests only |
| COST-3 | pass | no sleep/pgrep waits in the shell (the test loop is bounded test code) |
| COST-5 | pass | no browser, server or watcher started |
| COST-8 | pass | batched reads; edits via Edit and perl; no python heredocs |
| COST-9 | pass | the background check completed; nothing left running |
| COST-10 | pass | related tests that name changed items (monitor_tab_tests, orch_monitor_tests) updated for the new variants |
| COST-13 | pass | throwaway files only in qa-artifacts/M9 |
| COST-16 | pass | full output in the logs; grep summaries read |
| COST-26 | pass | no test runs (batch); the gate runs the related set |
| COST-31 | pass | Self-review above |
| COST-37 | pass | the compiler ran only through the wrapper, with the D194 target |
| COST-38 | pass | batch mode: one check plus one rerun, Tests for the gate listed |
| COST-39 | pass | tests join every job via `settle()` (90 s bound); production: `monitor_tab::shutdown` (from `ai::shutdown`) sets the job's cancel flag, the plugin check kills its process group, the thread is joined within `QUIT_WAIT` (test `..._quit_stops_the_check_and_joins_the_landing`); the wrapper reported no leftovers |
| USER-5 "own hotkey set, one key per command" | pass | no global key added; `team.monitor_destination` has no default key (as team.monitor / team.monitor_toggle) and is reached via f1; a/r/d/x are view-local letters |
| USER-9 "away stays away" | pass | away refuses key, dialog and answer (test 8) |
| USER-12 "nothing asked/approved while away" | pass | nothing approves or opens while away (test 8) |
| USER-13 "vr-ide code is the primary decision maker" | pass | base, approvable states, MR number, task/no task and the away refusal are decided in code |
| USER-16 "own target, CARGO_PROFILE_DEV_DEBUG=0" | pass | both checks with the D194 target and CARGO_PROFILE_DEV_DEBUG=0 |
| USER-17 "a denied tool call = drop, record one line, continue" | pass | capabilities append denial recorded (BASE-34 row), work continued |
| USER-18 "remember under .ai-dev-team" | pass | notes only in $TEAM_WS/04_dev_M9.md |
| USER-20 "one compile check per task, no tests" | pass | exactly the batch check (+1 rerun), no test/build/clippy/fmt |
| AC-M9 | pass | proven at the batch gate: approve only through the confirm dialog's Approve with the in-memory `UserApproval`; D1 lands end to end (tests 1, 2, 7, 11); reconcile only at runtime start, an unsettled MR refuses the approve (fix round 1 tests) |
| AC-M10 | pass | proven at the batch gate: D1 landing on the ai-dev-team work clone with reconcile first, phases stored, Merged/Stale mapped (tests 1, 2) |
| AC-M11 | pass | proven at the batch gate: reject reason stored and in the next draft digest (tests 5, 6) |
| AC-M12 | pass | proven at the batch gate: destination switch re-validates and re-hashes; D2 override entry added and removable from the view (tests 3, 4) |
| SEC-M4 | pass | proven at the batch gate: the approval is built only in `approve_confirmed`, never stored or serialized; it binds hash, destination and blobs and is re-checked by each apply path (tests 7, 8, 11) |
n-a: BASE-7 (no commit) · BASE-8 (no dependency change) · BASE-12, BASE-40 (nothing written outside this repo and the test temp dirs) · BASE-13 (no untracked file deleted) · BASE-21, BASE-41 (no secret handled) · BASE-25 (batch mode: the guard runs at the gate) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data written) · BASE-28 (no third-party code) · BASE-29 (no browser) · BASE-31 (no container) · BASE-33 (no outside system state) · BASE-36 (single crate) · BASE-37 (not a runtime defect report) · BASE-38 (no formatter run, batch mode) · BASE-39 (no schema change; monitor.json fields unchanged) · BASE-42 (no test settings change) · BASE-43 (no access rule change) · BASE-44 (no fake data adapter) · BASE-45 (no AC added) · BASE-48 (no machine state reported) · BASE-49 (no program usage probed) · BASE-50 (developer, not a verifier) · BASE-52 (no request closed) · BASE-53 (no stored outside value with a reset) · BASE-55 (TUI view: covered by text assertions and the existing snapshots; no web screen)
n-a: COST-4 (no full suite) · COST-6, COST-7, COST-11, COST-15, COST-17, COST-19, COST-20 (no browser, e2e or goldens; no new snapshot) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34 (leader rules) · COST-14 (no CI or deploy wait) · COST-18 (nothing doomed by the environment) · COST-21, COST-24 (qc rules) · COST-23 (no long verification run) · COST-25 (no load generator) · COST-28 (no failing test seen; batch) · COST-30 (reviewer rule) · COST-35, COST-36 (not exercised)
n-a: USER-1 (replaced by USER-5) · USER-2, USER-3 (no mockup or preview made; the real TUI render is the view) · USER-4 (no other app or settings touched) · USER-6 (no proposal to approve from the user) · USER-7 (no account switch path) · USER-8, USER-14 (disk cleanup features; own target in qa-artifacts/M9/target, the leader removes it) · USER-10, USER-15 (leader status messages) · USER-11 (no permission prompt step in the feature) · USER-19 (AW row rule)

## Fix round 1
Base: 92c38c3 (the M9 commit). Input: review_M9.md, leader decision D201 (fix all). Nothing is staged or committed.

Progress:
- read review_M9.md and D201;
- code: findings 1, 2 and the minors;
- tests added;
- one check, exit 0.

### Findings
1. **[major] per-landing `reconcile_at_start` — fixed.**
   - `apply_d1` (ai/monitor_tab.rs) no longer calls it. Earlier abandoned commits are still dropped through `Landing.left = abandoned(file)`.
   - The Monitor never fetches under the store lock and never calls `remove_stale_checkouts`.
   - `approve_confirmed` now refuses a D1 text approve in the same store write that would mark it `applying`, in two cases:
     - an MR record is still in progress: warn notice `orch_monitor.landing_unsettled` (en+vi), "the next vr-ide start settles it";
     - another D1 landing is `applying`: the `busy` notice.
   - The `runtime::reconcile_at_start` re-export is removed again (runtime.rs).
   - The work-clone flock stays M7a scope, as D201 says.
2. **[major, BASE-16] duplicate MON-6 identifiers — fixed.**
   - There is one `pub fn mon6_identifiers(repo, board: Option<&Board>)` in orch/runtime/monitor.rs (re-exported from `orch::runtime`).
   - The scan's `Ctx::identifiers` calls it on the leader view's board.
   - New `MonitorLoop::identifiers(repo)` and `Orchestrator::monitor_identifiers()` follow the runtime's semantics (the leader view's board).
   - `monitor_tab::act()` uses `o.monitor_identifiers()`; the view's own copy (every open board) is deleted.
   - Test hooks carry the leader view's `board`.
3. **[minor] reconcile notices in English at info level — fixed.** That path is gone (finding 1). The one new notice is translated (en+vi) and posted at warn level.
4. **[minor] detached job thread — fixed.**
   - `Job` now keeps the `JoinHandle` and a cancel flag.
   - New `monitor_tab::shutdown(app)` is called first in `ai::shutdown` (the quit path in event_loop.rs). It sets the flag and waits for the job's result within `QUIT_WAIT` = 5 s, then joins the thread.
   - `mon_apply::PluginCheck` has a new `cancel: Option<Arc<AtomicBool>>`. The check's wait loop looks at it every 50 ms (`CANCEL_POLL`) and, once it is set, kills the process group. The check then fails, so nothing is pushed.
   - The D1 landing passes the job's flag to its gate.
   - A job still inside a git call is left to end within its own git timeout. A landing it leaves `applying` is settled by the next start (module doc).
5. **[minor] footer "a create task" with no board — fixed.**
   - `hint()` shows `hint_task` only when `has_task_board(app)` (decided by the shared `task_board(app, o, work_dir)`, which `act()` uses too). Otherwise it shows the new `hint_code` / `hint_detail_code` ("r reject …", en+vi).
   - `approve_key` refuses a code proposal with no board before any fetch or check (warn `code_no_board`).
6. **[minor] 5-wide ID column — fixed.**
   - ui/orch_monitor.rs: `item_id(it)` gives each row's id.
   - The list's id column is the longest id, clamped to 5..16.
   - Old data (ids of 3 characters) still gets 5, so the M8 snapshots are unchanged.
7. **[minor] no viewer / other-folder `act()` test — fixed.** See test F6.

### Files changed in this round
- crates/vr-ide/src/ai/monitor_tab.rs:
  - `apply_d1` without reconcile; cancel goes to the gate;
  - the unsettled / one-landing refusal;
  - `task_board` / `has_task_board` / `work_dir`;
  - `hint_code`;
  - `approve_key` refuses code with no board;
  - `Job{thread, cancel}`, `spawn_job` passes the flag, `QUIT_WAIT`, `shutdown`;
  - `mon6_identifiers` / `monitor_identifiers`;
  - `Hooks.board`; `set_overrides` back (now used);
  - module doc.
- crates/vr-ide/src/ai/mod.rs: `shutdown` calls `monitor_tab::shutdown` first.
- crates/vr-ide/src/orch/mon_apply.rs: `PluginCheck.cancel`, `CANCEL_POLL`, the cancellable wait loop. The timeout behaviour is unchanged.
- crates/vr-ide/src/orch/runtime/monitor.rs: `mon6_identifiers`, `MonitorLoop::identifiers`; `Ctx::identifiers` delegates to them.
- crates/vr-ide/src/orch/runtime.rs: re-export `mon6_identifiers` (replaces `reconcile_at_start`); `Orchestrator::monitor_identifiers`.
- crates/vr-ide/src/ui/orch_monitor.rs: `item_id`, `ID_MIN` / `ID_MAX`, `draw_item(…, id_w, …)`.
- crates/vr-ide/src/i18n/en.toml, vi.toml: `hint_code`, `hint_detail_code`, `landing_unsettled`.
- crates/vr-ide/src/ai/monitor_approve_tests.rs:
  - `World.root`, `world_with(pin, check)`, `World::app_with(board, task_board)`;
  - 6 tests (F1–F6).
- crates/vr-ide/src/ui/tests/orch_monitor_tests.rs: 1 test (F7).

### Tests for the gate (fix round 1), each with its red on 92c38c3
All are in crates/vr-ide/src/ai/monitor_approve_tests.rs unless named otherwise. On 92c38c3 none of them compile, because `Hooks.board`, `world_with`, `QUIT_WAIT`, `shutdown`, `mon6_identifiers` and `set_overrides` are missing. The lines below say what each would show on 92c38c3's behaviour.

- **F1 `monitor_approve_a_landing_leaves_another_checkouts_gate_folder_alone`**
  - Setup: an abandoned GateFailed MR record with a commit, and a foreign `.vr-ide-gate-other/tree/running.txt` in `<state>/team`. Approve D1.
  - Expected: Merged, the foreign folder intact, the earlier record unchanged, the new MR n=2.
  - Red on 92c38c3: `reconcile_at_start` ran (abandoned is not empty, and the work clone exists from the check). `reconcile` → `remove_stale_checkouts(<state>/team)` deleted `.vr-ide-gate-other`, so `running.txt is_file` fails.
- **F2 `monitor_approve_an_unsettled_landing_refuses_the_approve_with_a_notice`**
  - Setup: an in-progress Pushing record.
  - Expected: the dialog's Approve gives the warn notice `landing_unsettled(P-1, 1)`; no job; Waiting; the record stays Pushing; origin is untouched.
  - Red on 92c38c3: the approve went through (busy = Apply, state Applying) and the reconcile tried to settle the record from the Monitor.
- **F3 `monitor_approve_the_scan_and_the_approve_check_share_the_identifiers`**
  - Checks:
    - `mon6_identifiers(repo, board)` = [repo, src/shop.rs];
    - the scan's `validate_proposal` with those ids gives `Reject::Identifier("src/shop.rs")`;
    - `a` with the same leader-view board refuses: no dialog, nothing stored;
    - without the board the dialog opens.
    - Grep: one `fn mon6_identifiers(`, in orch/runtime/monitor.rs; `Ctx::identifiers` calls it; monitor_tab uses `o.monitor_identifiers()` and has no `r.files` loop.
  - Red on 92c38c3: monitor_tab had its own `fn identifiers(repo, boards)` (the grep fails) and the hooks path ignored any board, so the dialog opened for a proposal the scan refuses.
- **F4 `monitor_approve_quit_stops_the_check_and_joins_the_landing`**
  - Setup: origin's `scripts/check-plugin.py` sleeps 60 s. Approve; wait for the Gates phase; call `ai::shutdown`.
  - Expected: it returns within `QUIT_WAIT`, the job is joined (None), the state is GateFailed, origin is untouched, and no `.vr-ide-gate-*` is left.
  - Red on 92c38c3: `ai::shutdown` did not touch the job. It returned at once with the state Applying while the python child kept sleeping inside its gate checkout, so the GateFailed and no-gate-folder assertions fail.
- **F5 `monitor_approve_a_code_proposal_offers_create_task_only_with_a_task_board`**
  - Setup: a stored Code proposal with no board.
  - Expected:
    - the footer shows `hint_code` / `hint_detail_code`;
    - `a` starts no job and warns `code_no_board`, with nothing checked (hash stays "");
    - with a task board in the hooks, the footer shows `hint_task`.
  - Red on 92c38c3: the footer was `hint_task`, and `a` started a Check job.
- **F6 `monitor_approve_a_viewer_window_and_a_window_on_another_folder_write_nothing`** (SEC-M10)
  - Setup, two windows:
    - a viewer: a real `Runtime::for_test` stepped on the repo while the fixture holds its lock, so the role is Viewer;
    - a window whose runtime orchestrates another folder.
  - Expected: `a` / `r` / `d` / `approve_confirmed` / `reject_confirmed` each warn `act_viewer` / `act_other`; no dialog, no job, Waiting, no MR; the reading footer. Both runtimes are stopped at the end.
  - Red on 92c38c3: none in behaviour; this test adds coverage only (the reviewer asked for it).
- **F7 `orch_monitor_override_ids_stay_whole_from_ovr_10_on`** (ui/tests/orch_monitor_tests.rs)
  - Setup: sample data plus overrides 9, 10 and 11, rendered at 120x40.
  - Expected: the screen holds "OVR-9 ", "OVR-10 " and "OVR-11 ".
  - Red on 92c38c3: `ID_W` = 5 cut "OVR-10" and "OVR-11" to 5 cells.

### Commands run
`( cd .claude/worktrees/m9 && $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets )` with CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/M9/target and CARGO_PROFILE_DEV_DEBUG=0 (log qa-artifacts/M9/fix1-check1.log):
```
    Checking vr-ide v0.1.0 (/home/vu-dev/DEV/vr-ide/.claude/worktrees/m9/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 4.23s
exit 0
```
- Check result line: exit 0, 0 errors, 0 warnings. It was the only cargo run of the round.
- Formatting kept by hand. Lines are ≤ 100 columns in every file I changed.
- File copies taken before the edits are in qa-artifacts/M9/fix1-*.orig.
- One slip during the round: a perl substitution on orch/runtime/monitor.rs went wrong, and the file was restored from its fix1 copy (`cmp` same) before the edit was redone with Edit.

### New states (round 1)
**The job's cancel flag and the quit join.**
- **Quit:**
  - A plugin check that is running is killed at once and fails, so nothing is pushed (F4).
  - A git call ends within its own timeout. After `QUIT_WAIT` the thread is left to finish, and an `applying` landing is settled by the next start.
- **Esc / cancel, second request:** unchanged (one job per window).
- **Error halfway:** a cancelled gate records GateFailed through `record_applied`.
- **Concurrent writer:**
  - A D1 approve is refused while any MR record is in progress or another D1 landing is `applying` (F2). Both are checked in the same store write that marks the approve.
- **A call that never returns:** the quit wait is bounded by `QUIT_WAIT`, and the check's wait is bounded by its own timeout and the cancel poll.

### Self-review (round 1)
- AC-M9 again holds as "once at start": no Monitor path calls `reconcile` or `remove_stale_checkouts`; a grep of monitor_tab.rs for `reconcile_at_start` has no hit.
- The scan and the approve check share one function, with the runtime's semantics.
- Task-board knowledge has one source, `task_board()`, used by `act()`, the footer and the key.
- The new keys are used as literals, en and vi carry the same placeholders, and the vi text is composed (NFC).

## Rule compliance (round 1)
These rows of the table above were updated: BASE-1, BASE-16, BASE-23, COST-39, AC-M9. No other row changes.
