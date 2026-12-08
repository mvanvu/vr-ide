# FX-MPR Phase 5 correctness major: PR lane keyed by the leader tab RunId

Worktree: `.claude/worktrees/ws2-fx-mpr` (branch team/ws2-fx-mpr, base b3eb4eb). Mode: fix. Side fe. Batch build mode (USER-20): no tests run here; one queued cargo check.

## Progress
- start: read inputs
- read: mon_pr.rs run_key, runtime/monitor.rs pr_lane/run_key_of/set_leader, runtime.rs tick, ai/run_record.rs RunId, tests (mon_pr_tests, runtime/monitor_tests)
- code: mon_pr::run_key keyed by team run id (team:<RunId>), mon_pr::adopt_legacy; monitor.rs View.run + set_leader(session, run) + pr_lane/run_key_of; runtime.rs tick passes s.run; mon_model.rs doc line
- tests written (monitor_tests: a_new_leader_session_of_the_same_team_run_commits_onto_the_same_branch; mon_pr_tests: run key + 2 adoption tests); rustfmt on changed files clean; cargo check queued
- cargo check: exit 0, no warnings; target dir removed

## Finding and root cause
`mon_pr::run_key` named a team run `leader:<claude session id>`; `orch/runtime.rs` tick fed it the team tab's `s.usage.session_id`, which changes on `/clear` (auto_clear types it into team leaders), account switch, restart, restore and promote with a new conversation. `current()` finds the open branch only by that key (`pr.open_run(run)`), so the next proposal of the same run got `Base::New` → a second `team-rules/<n+1>` branch and PR, P2's base without P1 (AC-M2 / D-WS2-8 broken).

## Fix
- `crates/vr-ide/src/orch/mon_pr.rs`: `run_key(team_run, runtime)` → `team:<RunId>` (the leader tab's `ai::run_record::RunId`, random per team start, kept by restarts, account switches, a reopened tab — session file `run` — and the promote's pinned run), else `runtime:<epoch>` as before. New `adopt_legacy(store, session, run)` for stores written before the fix (below).
- `crates/vr-ide/src/orch/runtime/monitor.rs`: the view keeps both the leader's claude session (`leader`, still what the transcript collector and stages read) and the tab's team run id (`run`); `set_leader(session, run)`. The PR lane waits until the run id is known (was: the session) and builds its key from it; `run_key_of` (the Monitor view's approve / revert and the header) uses the same run id. Before claiming, the lane calls `adopt_legacy` with the current session; a store error there gives one notice per session (`PrLane.legacy_refused`), not one per tick.
- `crates/vr-ide/src/orch/runtime.rs`: `set_monitor_leader(session, run)`; the tick takes both values from the same team tab (first team tab with a grant serving the root that has a session id or a run id).
- `crates/vr-ide/src/orch/mon_model.rs`: doc line of `PrRun.run` only (named the old key) — one-line deviation from the file list, doc only.
- Identity is decided by code (USER-13): the tab's RunId is created by `RunId::fresh()` in team_start and carried by vr-ide; the model never names the run.

## Stored runs keyed `leader:<session id>` (in-flight state after the upgrade)
- The newest **open** run stored as `leader:<S>` where S is the watched leader's **current** session id is renamed to `team:<RunId>` once, when `team:<RunId>` has no open run of its own (`mon_pr::adopt_legacy`, called by the PR lane every tick before it claims; a cheap read when nothing matches). Its branch, pull request, push state and commits are kept, so the run's next proposal is one more commit on that branch and PR.
- The rename runs under `WORK_LOCK` (`try_lock`; while an approve/revert holds the clone it is tried on the next tick), so an approve never looks up the key between the check and the rename.
- Not taken over: closed legacy runs (merged/closed on GitHub: a new branch is right), legacy runs of another session id (a run whose session already changed before the upgrade cannot be tied to a team run by code — those branches and PRs stay on GitHub as they are and the store keeps them as records; nothing more is committed to them), and any legacy run when the team run already has its own open run.
- If the Monitor view's Approve commits in the first tick window before the lane ran the adoption, the team run opens its own branch and the legacy one stays as a record (one-time, upgrade only).

## Files changed
- crates/vr-ide/src/orch/mon_pr.rs
- crates/vr-ide/src/orch/runtime/monitor.rs
- crates/vr-ide/src/orch/runtime.rs
- crates/vr-ide/src/orch/mon_model.rs (doc line)
- crates/vr-ide/src/orch/mon_pr_tests.rs
- crates/vr-ide/src/orch/runtime/monitor_tests.rs

## Tests for the gate
| Test | Proves | Red before the fix |
|---|---|---|
| `orch::runtime::monitor_tests::a_new_leader_session_of_the_same_team_run_commits_onto_the_same_branch` (monitor_tests.rs) | the brief's red→green: leader session `lead-1` → P-1 committed on `team-rules/1`; session becomes `lead-2` (same `TEAM_RUN`); P-2 (an edit of P-1's text) → `in PR`, still one run keyed `team:<TEAM_RUN>`, commits [P-1, P-2], origin `team-rules/1` holds P-2 and `team-rules/1^` holds P-1, no `team-rules/2`, `monitor_run_key` = `team:<TEAM_RUN>` | with the session as key, P-2 gets `Base::New` (origin main, without P-1): its old text is not in the base → `stale`, and a second run would be opened; the assert `state == InPr` fails |
| `while_on_the_pr_lane_commits_an_accepted_text_proposal_to_its_run_branch` (monitor_tests.rs, updated) | the lane waits until a leader tab's run is known, then keys its run `team:<TEAM_RUN>`; view approve key is the same | — (updated to the new `set_leader(session, run)`) |
| `orch::mon_pr::tests::the_run_is_the_leader_tabs_team_run_else_the_runtime` (mon_pr_tests.rs, renamed from `the_run_is_the_leader_session_else_the_runtime`) | `run_key(Some(id))` = `team:<id>`; empty / None → `runtime:<epoch hex>` | old code returned `leader:<id>` |
| `orch::mon_pr::tests::an_open_run_stored_under_the_leaders_session_goes_on_under_its_team_run` | a store run keyed `leader:sess-1` is not taken by another session, is taken by `sess-1` once and renamed to the team key; P-2 then lands on the same `team-rules/1` (parent = P-1's head), one `pr create` | new function |
| `orch::mon_pr::tests::a_closed_or_already_replaced_legacy_run_is_not_taken_over` | closed legacy run, a team run with its own open run, empty session or run → nothing renamed | new function |

Related set for the gate (COST-10): `cargo test -p vr-ide orch::mon_pr::tests`, `... orch::runtime::monitor_tests`, `... ai::monitor_approve`, `... orch_monitor_tests` (files that mention `run_key` / `monitor_run_key`: mon_pr_tests.rs, runtime/monitor_tests.rs, ai/monitor_approve_tests.rs, ui/tests/orch_monitor_tests.rs — the latter two only use a run key string, unchanged).

## Commands run + result
- `rustfmt --edition 2024 --check` on the 6 changed files: first run showed diffs only in my new code (mon_pr.rs:208, mon_pr_tests.rs:1253/1275, monitor_tests.rs:1074/1094); `rustfmt --edition 2024 mon_pr.rs runtime/monitor_tests.rs`; re-check → `fmt-clean`.
- `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FX-MPR/target $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets`: waited for the heavy slot (held by ws2-fx-l1), then `Checking vr-ide v0.1.0 (.../ws2-fx-mpr/crates/vr-ide)` / `Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 01s`, exit 0, 0 warnings, 0 errors (log: qa-artifacts/FX-MPR/check.log). Target dir `qa-artifacts/FX-MPR/target` deleted after. No leftover processes reported by the wrapper.

## New states (round 1)
- `View.run` (leader tab's run id): set every UI tick with the session from the same tab; a tab closed → None → the lane takes nothing (as before with no session), approve falls back to `runtime:<epoch>` (as before).
- `PrLane.legacy_refused`: sessions whose adoption write failed; one notice each, no retry loop; quitting drops it (in-memory). Adoption itself: atomic in one store write; a concurrent approve is excluded by `WORK_LOCK`; a held lock → retried next tick (no wait on the monitor thread); a hung store write is the same `update` path every other lane write uses.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| stable team run identity | `grep -rn RunId crates/vr-ide/src` | reused `ai::run_record::RunId` on `AiSession.run` (no new id) |
| store write with stale retry | mon_pr.rs | reused `mon_pr::update` and `PrBook::open_run` |
| clone exclusion | mon_pr.rs | reused `WORK_LOCK` |

## Self-review (COST-31)
- Every key user goes through `run_key` (lane, `run_key_of` → `monitor_run_key` → Monitor view approve, header). `grep -rn "run_key\|monitor_run_key"` checked: no other caller derives a key from the session.
- The transcript collector still reads `View.leader` (session id) — unchanged behavior for scans/stages.
- Multi team tabs on one root: both values now come from one tab (the first with a session or run id); before, the first tab with a session id. One team leader per root is the normal case.
- Promote in place (D-WS2-6): the promoted tab gets its own new RunId → its own PR (a new team run), and keeps it across the `--resume` restart; a failed promote clears `run` (tab no longer team).
- No secrets or model text reach the key; no new i18n key (the one new notice follows the lane's existing English `monitor:` notices).

## i18n keys for the leader
None.

## Out-of-scope issues noticed
- `ai/monitor_approve_tests.rs` and `ui/tests/orch_monitor_tests.rs` use the string `leader:...` as a sample run key; harmless (any string), left as is.

## Rule compliance

| Rule | Status | Evidence |
|---|---|---|
| USER-20 "batch mode: no cargo build/test/clippy; one cargo check" | pass | only cargo command: one `cargo check --workspace --all-targets` via run-heavy, CARGO_TARGET_DIR=qa-artifacts/FX-MPR/target, exit 0, target deleted after |
| USER-13 "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | pass | run identity chosen by code: `mon_pr::run_key` from the tab's `RunId` (`orch/runtime.rs` tick), legacy hand-over by `mon_pr::adopt_legacy`; no model input |
| AC-M1 | pass | first commit still opens `team-rules/1` on origin: `while_on_the_pr_lane_commits_an_accepted_text_proposal_to_its_run_branch` (updated) |
| AC-M2 | pass | `a_new_leader_session_of_the_same_team_run_commits_onto_the_same_branch`: session change → P-2 one more commit on `team-rules/1`, parent = P-1, no second run (gate) |
| AC-M3 | pass | lane gating unchanged (`next_auto` on `state.on`); the lane only also waits for the tab run id (monitor.rs pr_lane) |
| AC-M4 | pass | revert path unchanged: `revert` finds the run by proposal (`PrBook::holding`), not by the key |
| AC-M5 | pass | nothing pushed to the plugin branch: push code untouched; updated lane test asserts `main` unchanged |
| AC-M6 | pass | approve key = `run_key_of` = same tab run id as the lane (monitor.rs run_key_of; test asserts `monitor_run_key` = `team:<TEAM_RUN>`) |
| AC-M7 | pass | access / push path (`WorkClone::push_rules_branch`, gh retry) untouched by the diff |
| AC-M8 | pass | PR title/body template untouched (`pr_body`, `pr_title` not in diff) |
| AC-M9 | pass | `applying` give-back at store open untouched; adoption is one atomic store write (`mon_pr::update`) |
| BASE-1 | pass | diff = the 3 listed files + their 2 test files + one doc line in mon_model.rs (noted as deviation) |
| BASE-2 | pass | fix follows the reviewer's suggestion (key by the tab RunId through set_monitor_leader) |
| BASE-3 | pass | red→green test listed in `## Tests for the gate` with the expected red reason (batch mode: run at the gate) |
| BASE-10 | pass | related set and gate commands listed in `## Tests for the gate`; run at the batch gate (USER-20) |
| BASE-14 | pass | cargo check ran as a background task; turn ended until it finished |
| BASE-15 | pass | no process stopped; nothing of mine left running |
| BASE-16 | pass | `## Reuse` table: RunId, `update`, `open_run`, `WORK_LOCK` reused |
| BASE-19 | pass | notes created before the first edit, progress lines per step |
| BASE-20 | pass | `leader:` key removed only from `run_key`; grep: other `leader:` strings are asker keys (tools.rs, mcp.rs) or sample strings in tests |
| BASE-22 | pass | new names follow neighbours (`adopt_legacy`, `legacy_refused` beside `refused`, test names in sentence form) |
| BASE-23 | pass | both entry paths keyed by the run id: lane (monitor_tests) and view approve (`monitor_run_key` asserted) |
| BASE-24 | pass | nothing staged or committed |
| BASE-38 | pass | rustfmt --edition 2024 only on the changed files; --check clean |
| BASE-51 | pass | no mutation or debug line in a project file |
| BASE-54 | pass | build output only in qa-artifacts/FX-MPR/target, deleted after |
| COST-1 | pass | heavy command through run-heavy.sh |
| COST-8 | pass | edits with Edit and `perl -pi -e`; no python heredocs |
| COST-9 | pass | nothing left running (background check finished, exit 0) |
| COST-10 | pass | related set includes files that mention `run_key`/`monitor_run_key` (listed in notes) |
| COST-13 | pass | scratch only in qa-artifacts/FX-MPR (check.log) |
| COST-26 | pass | only related tests named for the gate |
| COST-31 | pass | `## Self-review` section above |
| COST-37 | pass | compiler command through the wrapper with the brief's target dir |
| COST-38 | pass | batch mode: one check, tests listed under `## Tests for the gate` |
| COST-39 | pass | wrapper reported no leftover processes (check.log) |
n-a: BASE-4, BASE-5, BASE-6, BASE-7, BASE-8, BASE-9, BASE-11, BASE-12, BASE-13, BASE-17, BASE-18, BASE-21, BASE-25, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-52, BASE-53, BASE-55 (not exercised: no commit, dependency, UI, merge, guard command or secret output in this fix; the guard runs at the batch gate)
n-a: COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-11, COST-12, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36 (not exercised: no browser, sweep, e2e, server or long verification run)

## Quick pass 1
- start: reviewer minor monitor.rs:784 (approve without a team run commits under runtime:<epoch>)
- code: mon_pr::run_key → NO_RUN ("") without a team run; current() refuses NO_RUN (covers validate_for_pr and commit); Shared.epoch removed (no reader left); tests written; rustfmt clean; cargo check queued
- cargo check: exit 0, 0 warnings, `Finished dev profile ... in 45.33s` (log qa-artifacts/FX-MPR/check-qp1.log); target dir deleted after

### Finding (reviewer minor, monitor.rs:784) — fixed
With no tracked leader tab (tab closed, or inside `restart_in`) `run_key_of` fell back to `runtime:<epoch>`, so the Monitor view's D1 approve (`a`) opened a separate branch and PR under that key while the lane committed nothing.

### Choice: refuse, not "newest open `team:` run"
Refused, because the newest open `team:` run can belong to another team run: an earlier run whose PR is still open (never merged), a second team tab, or a run whose tab was closed for good. Code cannot tell from the store which of those the proposal belongs to, so attaching to it could put a commit on the wrong run's PR. Refusing cannot attach anywhere. The proposal keeps `waiting` (approve never marks it `tried`), and the lane commits it on the right run once the leader tab's RunId is known again.

### Change (diff vs 753f7f7)
- `crates/vr-ide/src/orch/mon_pr.rs`: `run_key(team_run)` drops the runtime fallback; with no team run it returns `NO_RUN` (`""`, documented const). `current()` refuses `NO_RUN` before any git call, with `NO_RUN_TEXT`. It is the one base look-up shared by `validate_for_pr` (the check before the confirm dialog) and `commit` (after Approve; `refused()` puts the proposal back to `waiting` with the existing `mon_pr.not_committed` notice, en/vi). `adopt_legacy` already ignores an empty run.
- `crates/vr-ide/src/orch/runtime/monitor.rs`: `run_key_of` / `pr_lane` call `run_key` without the epoch. `Shared.epoch` is removed because nothing reads it any more (the taps still get the epoch through `Shared::new`). Doc comments updated.
- `MonitorLoop::run_key` / `Orchestrator::monitor_run_key` still return a key (`NO_RUN`) rather than `None`, so the view's other actions (revert `r`/`d`, which find their run by proposal; D2 override; code proposals) keep working without a leader tab. In `ui/orch_monitor.rs`, `header_run` gets no open run for `""` and falls back to the newest open run, as for a viewer, so that file is unchanged (FX-MIN owns it).

### Tests for the gate (quick pass 1)
| Test | Proves | Red before |
|---|---|---|
| `orch::mon_pr::tests::without_a_known_team_run_an_approve_commits_nothing_and_the_proposal_waits` | `validate_for_pr(NO_RUN)` errs, naming the leader tab; `commit` with `NO_RUN` warns, the proposal is `waiting` again, no run is recorded and it is not marked `tried`; then the lane (`fx.auto`, run known) commits it on `team-rules/1` keyed `RUN` with one `pr create` | old code accepted the fallback key and opened its own `team-rules/1` + PR: `expect_err` fails |
| `orch::mon_pr::tests::the_run_is_the_leader_tabs_team_run_else_none` (renamed) | `run_key(None)` / `run_key(Some(""))` = `NO_RUN` | old: `runtime:ff` |
| `orch::runtime::monitor_tests::while_on_the_pr_lane_commits_an_accepted_text_proposal_to_its_run_branch` (one assert added) | before `set_leader`, `monitor_run_key()` = `Some(NO_RUN)`, i.e. the view's approve has no run to commit under | old: `runtime:<epoch>` |

### Commands
- `rustfmt --edition 2024 --check` on the 4 files changed this round: diffs only in my new test (mon_pr_tests.rs:1236), formatted, re-check `fmt-clean`.
- One queued `cargo check --workspace --all-targets` via run-heavy (CARGO_TARGET_DIR=qa-artifacts/FX-MPR/target): exit 0, 0 warnings; target deleted.

### New states (quick pass 1)
- `NO_RUN`: approve with the leader tab closed → refused at the check (nothing claimed). Tab closed between the check and Approve → `commit` refuses and gives `waiting` back. A second approve → refused the same way. Quit → nothing was written. The lane never uses `NO_RUN` because it waits for the run id.

### i18n keys for the leader (quick pass 1)
None: the refusal reuses `mon_pr.not_committed` (en/vi) with the English reason in `{error}`, the same way git/gh errors fill it. The check-time error is a plain English warn, like the other `validate_for_pr` errors.

Rule rows touched this round: AC-M2, AC-M6 (approve can no longer open a second branch/PR for a run), BASE-3 (red→green test above), BASE-20 (`Shared.epoch` removed after grep: no other reader), USER-20 (second and last queued check of this pass). Nothing left running.

## Quick pass 2
- start: reviewer minor mon_pr.rs:181 NO_RUN_TEXT hard-coded English
- code: mon_pr.no_run key (en/vi, end of [mon_pr]); validate_for_pr(.., lang) + commit refuse NO_RUN with it; NO_RUN_TEXT and the current() guard removed; monitor_tab.rs call passes lang; tests updated; rustfmt clean; cargo check queued
- cargo check: exit 0, 0 warnings, `Finished dev profile ... in 46.33s` (log qa-artifacts/FX-MPR/check-qp2.log); target dir deleted after

### Finding (reviewer minor, mon_pr.rs:181): fixed
`NO_RUN_TEXT` was English-only, shown inside `mon_pr.not_committed` and returned raw by `validate_for_pr` (caller `ai/monitor_tab.rs:1152`).

### Change (diff vs 0d459a0)
- `crates/vr-ide/src/i18n/en.toml`, `crates/vr-ide/src/i18n/vi.toml`: one new key, `no_run`, added at the end of `[mon_pr]` (after `reverted`). No other line touched.
- `crates/vr-ide/src/orch/mon_pr.rs`:
  - `NO_RUN_TEXT` and the guard in `current()` removed.
  - New helper `no_run(lang, id)` returns `i18n::tf(lang, "mon_pr.no_run", id)`.
  - `validate_for_pr` takes `lang: Lang` and refuses `NO_RUN` with that text before taking `WORK_LOCK` or running git. Its work-clone open notice, which was hard-coded `Lang::En`, now uses `lang` too.
  - `commit` refuses `NO_RUN` right after loading the proposal: it gives back `waiting` and warns with the same text, without the `not_committed` wrapper.
- `crates/vr-ide/src/ai/monitor_tab.rs:1152`: the pre-dialog check passes the job's `lang`. Only this argument changed.
- `crates/vr-ide/src/orch/mon_pr_tests.rs`: the 6 existing `validate_for_pr` calls pass `Lang::En`.

### Tests for the gate (quick pass 2)
| Test | Proves |
|---|---|
| `orch::mon_pr::tests::without_a_known_team_run_an_approve_commits_nothing_and_the_proposal_waits` (updated) | `validate_for_pr(NO_RUN, Lang::Vi)` returns exactly `tf(Vi, "mon_pr.no_run")`, which starts with `Giám sát: ` and names P-1. `commit` with `Lang::En` warns with exactly the en text, which differs from vi. The proposal is `waiting` again, no run is recorded, it is not `tried`, and the lane commits it later. Red before: the error was the hard-coded English `NO_RUN_TEXT`, so `assert_eq!(e, tf(Vi, ..))` fails. |

### Commands
- `rustfmt --edition 2024 --check` on `orch/mon_pr.rs`, `orch/mon_pr_tests.rs`, `ai/monitor_tab.rs`: clean.
- One queued `cargo check --workspace --all-targets` through run-heavy, with `CARGO_TARGET_DIR=qa-artifacts/FX-MPR/target`: exit 0, 0 warnings. Target dir deleted after.

## i18n keys for the leader (quick pass 2)
- `[mon_pr] no_run`, added at the end of the section in both files:
  - en: `Monitor: proposal {id} was not committed: no team leader tab is open, so its team run's pull request branch is not known; it stays waiting and is committed once the leader tab is back`
  - vi: `Giám sát: đề xuất {id} chưa được commit: không có tab trưởng nhóm nào đang mở nên chưa biết nhánh pull request của lượt chạy nhóm; nó vẫn chờ và sẽ được commit khi tab trưởng nhóm mở lại`
- Merge note: FX-MIN edits other lines of the same files. This change adds one line after `reverted = ...` in each file.

Rule rows touched this round: BASE-1 (scope now also covers `ai/monitor_tab.rs` for one argument and the two i18n files for one key each, both as the coordinator allowed), BASE-3 (vi/en test above), USER-20 (the only queued check of this pass). Nothing left running.

## GF13
- Change: crates/vr-ide/src/ui/orch_monitor.rs (~line 429): the `app.tf(if run.url.is_some() {"orch_monitor.d_pr"} else {"orch_monitor.d_branch"}, ..)` call became an if/else of two `app.tf` calls, each with a literal key and the same args. No other non-literal tf key in the file.
- Commands: `run-heavy.sh cargo test -p vr-ide --lib i18n_tests` -> 18 passed, 0 failed; `rustfmt --check --edition 2024` on the file -> clean.
