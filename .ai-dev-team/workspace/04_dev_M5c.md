# M5c dev notes

Task: F4 follow-up of M5b (review_M5b.md m1): wire the override baseline at the call site in `ai/mod.rs::start_run`.
Worktree `.claude/worktrees/m5c`, branch team/m5c from master e1d47dc. Tools: Bash, Read, Edit, Write, Skill, Agent, Artifact, ToolSearch, SubagentHandback.

## Progress
- start: worktree .claude/worktrees/m5c, branch team/m5c
- code: pin_workers takes kept keys, starts view on early return; Orchestrator::start_leader_view; cfg(test) override_baseline; 3 tests in ai/team_native_tests.rs
- green1: 2 tests failed on test setup (multi-line argv broke `parse`; 0777 team dir stopped the start) -> raw_log helper, TooLarge file for the error case
- green2: 3 new tests pass
- red1: 3 FAILED under mutation (None / no view on early return), restored, cmp SAME
- guard: fmt check + clippy -D warnings exit=0
- related: 92 passed (ai::team_start orch::tools::monitor orch::mon_override orch::runtime)
- full lib: 2958 passed, 1 failed (remote_lifecycle retry, timing; passed on rerun alone); hook_roots 9 passed, no_vr_team 2 passed

## Files changed
- crates/vr-ide/src/ai/mod.rs: `start_run` passes `overrides.kept` (as `OverrideKeys`) to `pin_workers` unconditionally (also when `overrides.error` is set: kept is then empty). `pin_workers(app, token, kind, kept)` calls `pin_run_with_overrides(.., Some(kept))`; on the early-return path (no snapshot commit / no plugin source) it still starts the leader view with `Some(kept)` via `Orchestrator::start_leader_view`. Without an orchestrator it returns as before.
- crates/vr-ide/src/orch/runtime.rs: `Orchestrator::start_leader_view(token, Option<OverrideKeys>) -> bool` (token -> session key, same checks as `pin_run_with_overrides`); `#[cfg(test)] override_baseline(token)`.
- crates/vr-ide/src/orch/tools/monitor.rs: `#[cfg(test)] ToolEnv::override_baseline(session)` (reads the recorded baseline without filling it).
- crates/vr-ide/src/ai/team_native_tests.rs: `Env::raw_log` (starts() now parses it), helpers `override_keys`, `give_monitor_state`, `add_override`, and 3 tests:
  - `team_start_native_leader_override_baseline_is_its_prompt_listing`: the prompt (argv) carries P-1; baseline == prompt keys after a real native start; then with the monitor state set, P-2 appended between listing and pin is not in the baseline after the pin.
  - `team_leader_view_starts_on_the_early_return_path_with_the_prompt_keys`: plugin_dir names no commit -> the view still starts, with the given (empty) keys; an existing override P-1 is not taken as known.
  - `team_start_with_an_unreadable_override_listing_keeps_an_empty_baseline`: overrides file past the cap -> no prompt text, baseline Some({}) (not None), so P-1 is listed once readable.

## Commands (trimmed real output; logs in $TEAM_WS/qa-artifacts/M5c/)
- green2.log: `test result: ok. 3 passed; 0 failed; ... 2971 filtered out`
- red1.log (mutation: `Some(kept)` -> `None` in pin_run_with_overrides, early-return view -> `{ drop(kept); true }`; copy from mod.rs.orig, `cp` back, `cmp` SAME):
  - unreadable listing: `left: Some({(1, "eeaa8f4d…")}) right: Some({})` FAILED (old: later read taken as baseline)
  - prompt listing: `left: None right: Some({(1, …)})` FAILED
  - early return: `left: Some({(1, …)}) right: Some({})` FAILED
  - `test result: FAILED. 0 passed; 3 failed` / `SAME`
- guard.log: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> `Finished dev ... exit=0`
- related.log: `-- ai::team_start orch::tools::monitor orch::mon_override orch::runtime` -> `92 passed; 0 failed`
- full.log: `cargo test -p vr-ide --lib` -> `2958 passed; 1 failed; 15 ignored` (failed: remote_lifecycle_tests::remote_lifecycle_retry_after_the_tries_ran_out_runs_one_more_cycle; rerun.log: `1 passed` alone; module not in the diff, load timing)
- guards-tests.log: hook_roots `9 passed`, no_vr_team `2 passed`, exit=0
- `|| true` / `&& false` grep on the diff: no hit.

## Reuse
| Need | Reused | Note |
|---|---|---|
| start view without pin | `ToolEnv::start_leader_view` (M5b) | wrapped by `Orchestrator::start_leader_view`, same shape as `pin_run_with_overrides` |
| prompt keys | `ForLeader.kept` (M7b/M5b) | collected into `OverrideKeys` |
| test harness | `team_native_tests::Env`, `mon_override::tests::add`, `plugin_fixture::head` | nothing new for capabilities.md |

## Self-review
- The change in ai/mod.rs stays inside `start_run`'s pin call and `pin_workers` (AW-2 merge: no other hunk in the file).
- Lock order unchanged: `start_leader_view` takes the desk lock only.
- Non-Team kinds never reach `pin_workers` (grant only for Team); the match keeps them safe anyway.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: ai/mod.rs, ai/team_native_tests.rs, orch/runtime.rs, orch/tools/monitor.rs only; scope = F4 call-site wiring |
| BASE-2 | pass | no tool name/argument/reply changed; new pub `Orchestrator::start_leader_view` beside `pin_run_with_overrides` |
| BASE-3 | pass | tests written for the wiring; red1.log 3 FAILED under mutation of the new code |
| BASE-4 | pass | trimmed real output above (green2, related, full, guards) |
| BASE-5 | pass | guard, related, full lib, guards via run-heavy.sh |
| BASE-6 | pass | English why-comments (start_run pin call, pin_workers doc), no bug history |
| BASE-9 | pass | token -> session key check in `start_leader_view` (unknown/revoked token -> false, nothing started) |
| BASE-10 | pass | related set of changed files + gate the brief names; one off-diff failure rerun once |
| BASE-11 | pass | no stash/checkout/restore/reset; edits by Edit, perl (mutation), cargo fmt |
| BASE-14 | pass | builds/tests as background tasks, turn ended until notified |
| BASE-15 | pass | nothing killed; no pkill/killall |
| BASE-16 | pass | Reuse table above |
| BASE-17 | pass | no SDK/tool installed; nothing written to $TEAM_TOOLS |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress lines above |
| BASE-20 | pass | `starts()` now delegates to `raw_log` (no duplicated wait loop); `pin_run` still used by tests elsewhere |
| BASE-22 | pass | names follow `pin_run_with_overrides` / `start_leader_view` |
| BASE-23 | pass | three paths: pinned, early return, listing error |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard.log exit=0 (exact guard) |
| BASE-32 | pass | brief decisions applied: minimal change local to start_run (AW-2), full lib once |
| BASE-34 | pass | one hook denial (COST-8: python heredoc edit) -> redone with Edit; no workaround of the guard |
| BASE-35 | pass | USER rows below |
| BASE-38 | pass | `cargo fmt --all` touched only team_native_tests.rs (my file) |
| BASE-46 | pass | gate ran after the last code change (raw_log refactor before guard) |
| BASE-47 | pass | readers: leader/reviewer via this file |
| BASE-51 | pass | red from `qa-artifacts/M5c/mod.rs.orig`, cp back, `cmp` SAME |
| BASE-54 | pass | logs and target in `$TEAM_WS/qa-artifacts/M5c/` |
| COST-1 | pass | heavy runs via run-heavy.sh; single-test rerun direct |
| COST-2 | pass | developer tests only |
| COST-3 | pass | no sleep/pgrep waits |
| COST-4 | pass | full `--lib` once |
| COST-5 | pass | no browser/server/watcher started |
| COST-8 | pass | batched reads; python heredoc refused and replaced by Edit |
| COST-9 | pass | all background tasks completed; nothing left running |
| COST-10 | pass | related set = modules of the changed files |
| COST-13 | pass | only logs, mutation copy and target in `qa-artifacts/M5c/` |
| COST-16 | pass | full output in logs; grep summaries read |
| COST-26 | pass | red proof on the 3 targeted tests only |
| COST-28 | pass | remote_lifecycle failure passed on rerun, module not in the diff: flaky |
| COST-31 | pass | Self-review above |
| SEC-M3 | pass | no change to the report/init gate; leader view is started only for a known token (unknown -> false) |
| SEC-M8 | pass | baseline = prompt listing: an override another instance appends before the pin is shown to the leader, not silently taken as known (test 1, red1) |
| AC-M13 | pass | landed baseline untouched (`fill_baseline` still fills the landed part); related monitor tests green (92 passed) |
| USER-4 "vr-ide stays self-contained" | pass | no settings or other app touched |
| USER-11 "no step may stop on a permission prompt" | pass | no call asked for permission |
| USER-12 "the leader asks nothing while away" | pass | nothing asked |
| USER-13 "vr-ide code is the primary decision maker" | pass | code hands the prompt keys to the view at the start; no reliance on the model or a later read |
| USER-16 "parallel + CARGO_PROFILE_DEV_DEBUG=0 in their own target" | pass | `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/M5c/target CARGO_PROFILE_DEV_DEBUG=0` on every cargo run |
| USER-17 "a denied tool call = drop, record one line, continue" | pass | the COST-8 hook denial recorded under BASE-34; continued with Edit |
| USER-18 "remember under .ai-dev-team" | pass | notes only in $TEAM_WS/04_dev_M5c.md |
n-a: BASE-7 (no commit by me) · BASE-8 (no dependency change) · BASE-12, BASE-40 (nothing written outside this repo) · BASE-13 (no untracked file deleted) · BASE-21, BASE-41 (no secret or credential handled) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data written) · BASE-28 (no third-party code) · BASE-29 (no browser) · BASE-31 (no container) · BASE-33 (no outside system state) · BASE-36 (single app crate, no scope change) · BASE-37 (review follow-up, not a runtime defect report) · BASE-39 (no schema change) · BASE-42 (no test settings change) · BASE-43 (no access rule change) · BASE-44 (no fake data adapter flow) · BASE-45 (no AC added) · BASE-48 (no machine state reported) · BASE-49 (no program usage probed) · BASE-50 (developer, not a verifier) · BASE-52 (no request closed) · BASE-53 (no stored outside value with a reset) · BASE-55 (no screen)
n-a: COST-6, COST-7, COST-11, COST-15, COST-17, COST-19, COST-20 (no screens, browser, e2e or goldens) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34 (leader rules) · COST-14 (no CI or deploy wait) · COST-18 (full run not doomed by environment) · COST-21, COST-24 (qc rules) · COST-23 (no run over 30 min) · COST-25 (no load generator) · COST-30 (reviewer rule) · COST-35 (no COST-35 text known; nothing to apply)
n-a: USER-1, USER-5, USER-6 (keys / proposals, no UI) · USER-2, USER-3 (no mockup or UI) · USER-7 (no account switch path) · USER-8, USER-14 (disk cleanup features; own target in qa-artifacts/M5c/target, the leader removes it) · USER-9, USER-10, USER-15 (leader status messages) · USER-19 (AW-2 row)

## Quick pass
On commit 14b7838 (uncommitted changes, nothing staged).
- Reviewer minor (review_M5c.md): crates/vr-ide/src/ai/mod.rs `pin_workers` now logs what actually happened. Pin arm: "session ended before its snapshot was pinned" only when `pin_run_with_overrides` returns false. Early-return arm (no pin attempted): "no snapshot to pin for the leader's workers; its monitor view started", or "…, and its session ended before its monitor view started" when `start_leader_view` returns false.
- QC probes from `qa-artifacts/M5c/qc/team_native_tests.proposed.rs` adopted into crates/vr-ide/src/ai/team_native_tests.rs (the first 1434 lines of the proposal match the file exactly; lines 1435–1522 appended): `status_new`, `qc_override_appended_before_pin_is_new_in_monitor_status`, `qc_unreadable_listing_lists_override_once_readable`, `qc_early_return_view_has_prompt_keys_and_lists_new`, `qc_start_leader_view_unknown_or_revoked_token_is_false`. One change: the last probe's `assert!(… .is_none() || true)` asserted nothing (and `|| true` is grep-flagged). It is now: add P-1, the start with the revoked token returns false, and the session's baseline is `assert_ne!` the new keys (the refused start changed nothing).
- crates/vr-ide/src/orch/tools/monitor.rs: `monitor_status` widened from pub(super) to pub(crate), as QC noted.
- Gate (logs in `qa-artifacts/M5c/qp/`): guard.log `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` exit=0. related.log `-- ai::team_start orch::tools::monitor orch::mon_override orch::runtime`: `96 passed; 0 failed` (4 qc_ probes ok). No full lib (brief). `|| true` / `&& false` grep on the diff: no hit.
- Nothing left running.
