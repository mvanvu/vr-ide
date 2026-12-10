# BUG-MONIDLE Monitor ON since the morning, the Monitor view shows nothing

## Progress
- start: worktree .worktrees/monitor-idle, base 6001fbf
- read: mon_run.rs, runtime/monitor.rs, runtime.rs tick(), ai/mod.rs pin_workers, team_start leader_grant, mon_collect transcripts, ui/orch_monitor.rs header; hypothesis refined: Ctx::step returns before MonRun::tick while no native pin (latest_pinned_run None on the prose path) and runtime::tick watches only granted tabs; the view has no reason line

## Root cause (written early for the leader's checkpoint)
Hypothesis "the scan cadence reads vr-ide's own board and never fires on the prose path": partly right, but the board is not what stops it. Confirmed chain:
1. `orch/runtime/monitor.rs` `Ctx::step` returns before `MonRun::tick` while `ToolEnv::latest_pinned_run()` is None and no stage runs (`if pin.is_none() && !mon.running() && on { self.flags(..); return; }`). A pin exists only after `ai/mod.rs::pin_workers`, which runs only for a leader started with a native grant (AI_DEV_TEAM_NATIVE=1). On the prose path there is never a pin, so the state machine never ticks: no collector pass, no attempt, no store write.
2. `orch/runtime.rs::tick` picks the watched leader only among tabs with `team_grant.is_some()`, so a prose leader's claude session id (its transcript) is never handed to the collector either.
3. Even with a pin, a prose run would be held by the verifier gates: `mon_run::verifier_waiting` reads review/qc rows of the imported markdown board, which on the prose path are run by the leader's own subagents, never by a vr-ide verifier worker, so a row sitting in review/qc holds every scan.
4. The Monitor view (`ui/orch_monitor.rs`) has no line for why nothing runs: header "Monitor on · no scan yet" plus "Nothing yet: findings and proposals appear here after a scan", forever.
Evidence from the user's store (coordinator, 14:30): each `monitor.json` is 227 bytes and alone in its folder. A pretty-printed MonitorFile with `on: true`, no `last_scan`, an empty cursor map and no findings is exactly 227 bytes (python json indent=2 reproduction of serde's pretty output); one with `last_scan` set is 256+. Every scan attempt writes `last_scan` and `mon_run:start:*` keys first (`MonRun::attempt` → `persist`), so no attempt ever started in any of the three repos; consistent with (1).
Repo keys: the toggle (`monitor_tab::switch`) and the scheduler (`MonitorLoop::start`) both open the store with the runtime's `o.repo()` → `mon_store::repo_key` = sha256 of the canonical path, so within one vr-ide they cannot differ; symlinks canonicalize to one key. Three keys = three different canonical folders the window's first root has been (e.g. main tree vs a worktree, or other folders); not a mismatch between toggle and scheduler.

## Progress (cont.)
- plumbing (no behaviour): `MonitorSetup.history` (resolved once in `start_monitor`), `MonitorLoop::set_source` / `Orchestrator::set_monitor_source` (setters store only).
- RED (base logic, runtime-level replay of the user's situation: monitor on, prose leader tab, no native pin, markdown board with T1 in review, leader + subagent transcripts, scan due):
  `run-heavy.sh env CARGO_TARGET_DIR=… cargo test -p vr-ide --lib -- a_prose_path_run_is_scanned`
  `test orch::runtime::monitor_tests::a_prose_path_run_is_scanned_on_the_cadence_from_its_transcripts_and_markdown_board ... FAILED`
  `panicked at crates/vr-ide/src/orch/runtime/monitor_tests.rs:157:9: timed out waiting for the prose run's scan report`
  `test result: FAILED. 0 passed; 1 failed` (30.54s)
- incident: a `perl -pi` with `|` as delimiter and `\|` in the pattern mangled crates/vr-ide/src/ai/monitor_tab.rs (the first `t` of each line replaced). `git checkout --` was refused by the guard (BASE-11): BLOCKED-STEP, not retried. Repaired by the exact inverse of my own substitution (perl with `{}` delimiters); `git diff --stat -- crates/vr-ide/src/ai/monitor_tab.rs` then printed nothing (identical to HEAD) before the intended one-line edit was made with the Edit tool.
- code: mon_run.rs (Leader, Hold::NoRun, Status + record(), verifier gates native-only), runtime/monitor.rs (prose_pin from the run record, no early return, status/pin published, launch -> Result with reason), runtime.rs (leader tab: native first else prose team tab; set_monitor_source; monitor_status; monitor_pin), ai/monitor_tab.rs (approve uses monitor_pin)
- D-WS2-41 received mid-task: no further cargo command after the red run above; everything below is written and reviewed by reading only, rustfmt (not cargo) on my changed .rs files: `rustfmt --edition 2024 --config-path rustfmt.toml <files>`; `rustfmt --check crates/vr-ide/src/orch/runtime.rs` printed nothing.
- self-review fixes by reading: `match … => true, _ => false` → `matches!` (clippy match_like_matches_macro); `app.t(key)` with a variable key → two literal calls (i18n scanner `call_site_keys("app.t(key)")` is an error); RefCell cache read without a held borrow across the assignment.

## Fix (what changed)
- `crates/vr-ide/src/orch/mon_run.rs`: `Leader::{Native, Prose}`, `Tick.leader`; `Hold::NoRun` (no leader known: nothing collected, nothing started, a pending input keeps its attempts); verifier gates (slot free, ready review/qc row) only for `Leader::Native`; `Status{step, at, due, failure}` recorded by every `tick` (`due` = last scan or arming + 30 min for NotDue, oldest start of the hour + 1 h for HourlyCap; Busy keeps the stage's start, Probe keeps the last status; failure kept until a stage ends normally or monitoring goes off); `MonRun::status()`, `MonRun::not_started(why)`; module doc cadence updated.
- `crates/vr-ide/src/orch/runtime/monitor.rs`: no early return without a native pin; the watched run is the native pin, else `prose_pin()` = the leader tab's team run record (`ai::run_record::read`, cached per run id) on the window's plugin source; the tick always runs (`Hold::NoRun` when neither); `Shared.status` / `Shared.pin` published after each tick; `launch` returns the reason a stage did not start, handed to `MonRun::not_started`; `MonitorSetup.history` (shared claude history resolved once at start); `MonitorLoop::{set_source, status, pin}`.
- `crates/vr-ide/src/orch/runtime.rs` (shared file, minimal): `runtime::tick` watches a native team tab first, else a prose-path team tab of the folder (`team_grant.is_none()`), and hands the window's plugin source; `Orchestrator::{set_monitor_source, monitor_runs, monitor_status, monitor_pin}`; `start_monitor` fills `history`.
- `crates/vr-ide/src/ai/monitor_tab.rs`: the approve path's pin is `o.monitor_pin()` (prose run's snapshot too).
- `crates/vr-ide/src/ui/orch_monitor.rs`: one status line under the counts while on (`status_line` → `status_text`), warning style when a failure is named; i18n `orch_monitor.st_*` in `i18n/en.toml` and `i18n/vi.toml` (16 keys each).
- `docs/team.md` "The team monitor": prose path covered, cadence with the native-only verifier gates, the status line in "The Monitor view" (BASE-20).

## Shared files
- `crates/vr-ide/src/orch/runtime.rs` (tick's leader pick + 4 small accessors + `history` in `start_monitor`). Not touched: ai/roots.rs, account-switch code, ai/mod.rs, event_loop.rs, app.rs.

## Tests added (AC-3)
- `orch::runtime::monitor_tests::a_prose_path_run_is_scanned_on_the_cadence_from_its_transcripts_and_markdown_board` — real Orchestrator + MonitorLoop thread + real stage spawner + fake claude, injected clock, prose fixture: markdown `02_tasks.md` (T1 review, T2 in progress), leader + subagent transcripts in a shared-history folder, run record, no grant/pin. Proves: status `Wait(NoRun)` and no scan before the leader tab is named (AC-2); then a scan whose digest holds the leader line, the subagent line and the board row, then the draft on the run's snapshot; `last_scan == T0` (AC-1). RED on base logic (above), GREEN expected.
- `orch::mon_run::tests::a_prose_leader_is_scanned_on_the_cadence_without_the_verifier_gates` — prose leader with a review row and `max_verifiers 0`: NotDue → +30 min Started; a markdown row reaching done Started early; a high lead Started; the same with `Leader::Native` → `VerifierWaiting`.
- `orch::mon_run::tests::without_a_leader_nothing_is_read_or_started_and_the_status_says_no_run` — NoRun, cursor untouched, status step/at/due; the leader appears → Started; off → status Off.
- `orch::mon_run::tests::the_status_names_each_hold_with_its_time_and_the_last_failure` — NoInput (at), Probe keeps it, NotDue due = arming + 30 min, Busy keeps the start, Stalled failure text kept beside NotDue (due = start + 30 min), a launch reason via `not_started`, cleared by a normal end.
- `orch::mon_run::tests::the_hourly_cap_status_names_when_the_next_slot_frees` — HourlyCap due = first start + 1 h.
- `ui::tests::orch_monitor_tests::orch_monitor_an_on_monitor_always_says_why_no_scan_runs` — rendered view: on + no runtime → "Not watching: this window runs no team for this folder"; off → no line.
- `ui::tests::orch_monitor_tests::orch_monitor_each_state_of_the_scheduler_is_one_line_with_its_reason` — `status_text` for NoRun, NoInput, Probe, NotDue, HourlyCap, NoVerifierSlot, VerifierWaiting, Started(Draft), Ended(Stalled), NotDue+failure tail, Skipped: expected text, every placeholder filled, failure flag; Off → None.

## Tests for the gate (to run at the gate; heavy_slots 1, one command at a time)
T=/home/vu-dev/DEV/vr-ide/.ai-dev-team/workspace/qa-artifacts/BUG-MONIDLE/target ; W=/home/vu-dev/DEV/vr-ide/.worktrees/monitor-idle
1. Red proofs by mutation (BASE-51: copy, mutate, run, cp back, cmp):
   a. `cp $W/crates/vr-ide/src/orch/runtime/monitor.rs $TEAM_WS/qa-artifacts/BUG-MONIDLE/monitor.rs.orig`; `perl -0pi -e 's/None => match self\.prose_pin\(\) \{/None => match None::<PinnedRun> {/' $W/crates/vr-ide/src/orch/runtime/monitor.rs`; `$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$T cargo test -p vr-ide --lib -- a_prose_path_run_is_scanned` → expect FAILED "timed out waiting for the prose run's scan report"; `cp …/monitor.rs.orig $W/crates/vr-ide/src/orch/runtime/monitor.rs && cmp` both.
   b. `cp $W/crates/vr-ide/src/orch/mon_run.rs $TEAM_WS/qa-artifacts/BUG-MONIDLE/mon_run.rs.orig`; `perl -pi -e 's/if leader == Leader::Native \{/if true {/' …/mon_run.rs` → `cargo test -p vr-ide --lib -- a_prose_leader_is_scanned` FAILED (left `Wait(VerifierWaiting)` / right `Started(Scan)`); then (same copy) `perl -pi -e 's/let Some\(leader\) = t\.leader else \{/let Some(leader) = t.leader.or(Some(Leader::Prose)) else {/' …` → `cargo test -p vr-ide --lib -- without_a_leader_nothing` FAILED (left `Started(Scan)` / right `Wait(NoRun)`); restore with cp + cmp.
   (Base red for 1a already captured before the fix: FAILED, 30.54 s, timeout at monitor_tests.rs:157.)
2. Goldens, once, code final (COST-15): `INSTA_UPDATE=always $TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$T cargo test -p vr-ide --lib -- orch_monitor` then review `git -C $W diff --stat -- crates/vr-ide/src/ui/tests/snapshots` (10 orch_monitor snapshots: expected change = one new dim line "Not watching: this window runs no team for this folder" under the counts row, since `app_with` has `on: true` and no runtime). Header assertions use `lines().nth(1)` and stay valid.
3. Related: `$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$T cargo test -p vr-ide --lib -- mon_ monitor_tab orch_monitor runtime::monitor_tests i18n` (the brief's filter plus `runtime::monitor_tests` — the runtime file's tests do not match `mon_`/`monitor_tab`/`orch_monitor` — and `i18n` for the key scanner and en/vi parity).
4. Guard exactly: `$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$T sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'`.
5. `$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$T cargo test -p vr-ide --test remote_guard`.
6. BASE-37 replay: test 1a/3 `a_prose_path_run_is_scanned…` is the user's situation on a build (monitor ON, prose leader tab, markdown board, transcripts, scan due); before = RED above, after = the gate's run of it. A live replay in the installed vr-ide is not possible here (its state folder must not be read; a real claude leader would be needed).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| prose run's snapshot | `ai/run_record.rs`, `orch/worker.rs` PinnedRun, `ai/team_start.rs` plugin_source | reused `run_record::read` + the window's `PluginSource` → `PinnedRun` (no new snapshot logic) |
| scheduler / collector / view | capabilities.md M6b/M9 lines, `mon_run.rs`, `mon_collect.rs`, `ui/orch_monitor.rs` | extended `MonRun` (no parallel monitor), collector unchanged (already reads leader + subagents), status line added to the existing header |
| runtime test harness | `runtime/monitor_tests.rs` fx/owner/setup/FAKE_CLAUDE | reused; added `prose_history`, `prose_leader` |
| view test harness | `ui/tests/orch_monitor_tests.rs` app_with/screen/text | reused |
| fixture snapshot | `ai::plugin_fixture::pinned` | reused for the run record's commit and the source |

## Out of scope noticed
- The header's `scan <time> → <time>` is last scan + 30 min even when no input is pending; the new status line now says what actually holds. Left as is.
- Three repo keys in the user's store are three canonical folders (one per window root ever used), not a toggle/scheduler mismatch (both use `Orchestrator::repo`). If the user's window root is a worktree rather than the repo, the monitor watches that worktree's key; the leader may want to tell the user the monitor follows the window's first folder.

## Readers (BASE-47)
- The monitor's watched run / pin (changed: prose fallback): `runtime/monitor.rs` `Ctx::step` (stage launch, draft targets via `run_tick` → `draft_base`), `Ctx::launch`, `Orchestrator::monitor_pin` → `ai/monitor_tab.rs` approve `Act.pin` (was `latest_pinned_run`). Other `latest_pinned_run` readers (`tools.rs` spawn_agent pins per leader) unchanged on purpose: prose leaders start no vr-ide workers.
- The watched leader tab (changed: prose tab when no native one): `MonitorLoop::set_leader` → `View.leader` (collector transcripts), `View.run` (PR lane `run_key_of`, `Orchestrator::monitor_run_key` used by the approve path), all read the same pair.

## Self-review (COST-31)
Checklist over the diff: correctness (status kept on Busy/Probe, failure cleared on a normal end/off, stale `not_started` cleared on off/normal end, NoRun before any collect so the cursor is untouched), concurrency (view mutex and store mutex never nested in `prose_pin`/`step`; status/pin mutexes taken alone), no secrets (status texts are fixed strings + sanitized reasons), i18n literal keys only, clippy-prone patterns removed (`matches!`), no new dependency, docs match. Accepted behaviour widening inherent to AC-1: a prose run's accepted text proposals now also reach the PR lane (one branch per team run, as for native).

(The rule compliance table is at the end of the file, current after round 1.)

BLOCKED-STEP: restore of crates/vr-ide/src/ai/monitor_tab.rs with `git checkout --` — refused by the guard (BASE-11); repaired by an inverse edit instead (file identical to HEAD before the intended edit).

Round 0: DONE (batch mode per D-WS2-41: red proof, goldens, related tests, guard and remote_guard to run at the gate, commands above)

## Round 1
- start: fresh agent, worktree clean at e91a27b; read review_BUG-MONIDLE.md and round-0 notes
- backups of the round-1 files in qa-artifacts/BUG-MONIDLE/r1-orig/
- code: mon_run.rs (NoRun reasons, Tick.leader Result, Status.skipped/no_run, failed_now), runtime/monitor.rs (kind from the tab, prose_pin Result + refused cache + notice, run_tick shadow fixed), runtime.rs (pick with kind)
- tests: monitor_tests.rs native-without-pin + app-level pick test; mon_run tests updated
- docs/team.md, i18n en/vi, ui/orch_monitor.rs + test, runtime refused-record test; rustfmt on the 7 changed .rs files (`rustfmt --edition 2024 --config-path rustfmt.toml …`, no output)
- self-review pass: re-read every changed function for types (see `### Type re-read` below)

### Per finding
1. [blocker] fixed — `run_tick` (runtime/monitor.rs): the view's session is bound as `session` (`let (board, feature, session) = …`, `leader_session: session.as_deref()`); the parameter `leader: Result<Leader, NoRun>` goes into `Tick { leader, … }` untouched. No other binding named `leader` in `run_tick`.
2. [major] fixed — the kind comes from the watched tab, not from the pin. `runtime::tick` returns `(session, run, kind)` for the picked tab (`Leader::Native` for a tab with `team_grant`, `Leader::Prose` without, `Leader::Native` when none) and hands it through `Orchestrator::set_monitor_leader(session, run, kind)` → `MonitorLoop::set_leader(…, kind)` → `View.prose`. `Ctx::step`: a prose tab → `prose_pin(run, source)` with `Leader::Prose`; otherwise (native tab or none named) only `latest_pinned_run()` with `Leader::Native`; a native tab without a pin → `Err(NoRun::Unbound)` → `Hold::NoRun` (no collect, no start), never the prose fallback. Test: `a_native_leader_tab_without_its_pin_holds_and_is_never_scanned_as_prose` (run record + source present, scan due, T1 in review, tab Native, no pin → status `NoRun`/`Unbound` for 400 ms+, no scan, no folder, `monitor_pin()` None; then `pin_leader` → a native verifier gate holds).
   Red reasoning: under the round-0 logic (pin decides) the same fixture has no pin → `prose_pin()` succeeds → `Leader::Prose` → the scan starts (gates skipped) → `until("the unbound status")` times out and `runs(scan)` is non-empty. Gate mutation 1c below proves it.
3. [major] fixed — app-level test `the_window_hands_the_monitor_its_prose_team_tab_and_a_native_tab_goes_first`: a real `App` (`app_tests::test_app(repo)`) whose `Runtime` holds the test's orchestrator with its monitor; fake team tabs (`AiSession::new(TermTab::fake…)`, `team = true`, run id, usage session id; the native one with a real `team_start::leader_grant`). `runtime::tick(&mut app)` with only a prose tab → `MonitorLoop::watched()` = (prose session, run, `Prose`, source handed) and the monitor leaves `NoRun` and publishes the run record's commit as `monitor_pin()`. A native tab added AFTER the prose tab in tab order → watched = (native session, native run, `Native`, source) and status `NoRun`/`Unbound`.
   Red reasoning: back to `team_grant.is_some()` (native-only) → the first `watched` is (None, None, Native, true) → assert fails; `set_monitor_source` line removed → 4th element false → fails; a pick that takes the first team tab regardless of kind → the native step sees the prose tab → fails. Gate mutations 1d/1e.
4. [minor] fixed — `prose_pin` returns `Result<PinnedRun, NoRun>`: `NoRecord` (prose tab without a team run, or no record yet — not cached, it may still be written), `NoSource` (window plugin source unknown), `Unreadable(why)` (invalid run id or `run_record::read` Err). A refusal is cached per run id (`Ctx.prose: (run, Result<Oid, NoRun>)`; records are never replaced under one id) and gets ONE notice through `Shared::notice`. `Tick.leader: Result<Leader, NoRun>` carries the reason into `MonRun`, which records it in `Status.no_run` (only with `Hold::NoRun`). The view names each reason (`st_no_run`, `st_no_run_unbound`, `st_no_run_source`, `st_no_run_record`, `st_no_run_unreadable` (warning style, reason sanitized)). Tests: `a_refused_run_record_is_named_with_one_notice_and_not_read_again` (runtime: symlinked record → `Unreadable("…symbolic link")`, still so after the link is replaced by a valid record, exactly one "run record" notice), `without_a_leader_…_says_no_run` (mon_run: NoTab, then Unreadable carried), `orch_monitor_the_no_run_line_names_its_reason_and_a_skip_promises_no_retry` (view: each reason's text, only NoTab says "no team leader tab", unreadable flagged + sanitized).
5. [minor] fixed — `MonRun::failed` marks the tick's failed attempt (`failed_now = (stage, failures >= ATTEMPTS)`); `record` sets `Status.skipped` from it for `Ended(_, not Done)`, `DigestFailed`, `SpawnFailed` (keeps it beside later holds with the failure, clears it with the failure). The view uses `st_failed_skipped` ("…failed again (…); its input was skipped, waiting for new input") when `skipped`. Also: a failed write/spawn that skipped the input now names the attempt's own stage (the skipped input left no pending stage). Tests: `the_status_names_each_hold_…` (first stall `skipped == false`, the retry's failure `skipped == true` + one notice, kept beside the next NoInput), the view test above ("failed again … skipped", no "retried").
6. [minor] fixed — docs/team.md "The team monitor": tab kind rule (native first; native without a running claude → nothing scanned); paragraph re-wrapped at 100. "The Monitor view": status lines as a list incl. `Starting`, the NoRun reasons, retried vs skipped, and both `Not watching` lines (no team runtime / the monitor did not start); paragraph re-wrapped. `git diff -U0 docs/team.md | grep '^+' | awk 'length > 101'` → empty.

### New states (round 1)
- `View.prose` (tab kind): set every UI tick with session/run atomically under the view mutex; read once per step together with run/source (one lock), so a step never mixes two tabs. Tab closed → next tick names none → Native/NoTab. Quit: thread stops as before.
- `Ctx.prose` cache `(run, Result<Oid, NoRun>)`: a new run id replaces it; a missing record is not cached (re-read each tick: one `openat` ENOENT); a refused one is final for that id (records are never replaced, `rename_noreplace`). A hung read: `run_record::read` opens O_NONBLOCK|O_NOFOLLOW and refuses non-regular files (FIFO/device) before reading. Test: refused-record runtime test.
- `MonRun.failed_now`: reset at the start of every `tick`, taken by `record` in the same tick; no cross-tick state.
- `Status.skipped` / `Status.no_run`: in-memory status only; nothing stored (monitor.json unchanged).

### Type re-read (no compiler, D-WS2-41)
- `MonRun::step`: `let Ok(leader) = t.leader.as_ref().copied() else` (Result<&Leader,&NoRun> → Result<Leader,&NoRun>; no move out of `&Tick`). `tick`: `t.leader.as_ref().err()` → `Option<&NoRun>`. `record`: `failed_stage` is a closure over `failed_now` (Copy) and `store` (&), never borrows `self`, so `self.failure_text(&mut self)` in the same match is fine.
- `Ctx::step`: `(prose, named, run, source)` owned copies; `prose_pin(run, source)` takes them by value; `run`/`source` unused in the native branch (no move conflict). `prose_pin`: `cached: Option<Result<Oid, NoRun>>`, `Some(c) => c?`; the inner match yields `Result<Oid, String>` with `Ok(None) => return Err(NoRun::NoRecord)`; `map_err` closure uses `&self.shared` only.
- `run_tick`: parameter `leader: Result<Leader, NoRun>`, local `session: Option<String>`.
- `runtime::tick`: closure `leader(kind: Leader) -> Option<(Option<String>, Option<String>, Leader)>`; `unwrap_or((None, None, Leader::Native))`; `Leader: Copy + PartialEq`.
- Tests: no local shadows a helper (`runs_dir`, not `runs`, in the refused-record test); partial move of `pinned.source` before `&pinned.commit` (PinnedRun has no Drop); `leader_grant(app, root)` gets `&App` from `&mut App` by coercion; `Prose: Debug` for `unwrap`.

### Tests for the gate (round 1; replaces the round-0 list; heavy_slots 1, one command at a time)
T=/home/vu-dev/DEV/vr-ide/.ai-dev-team/workspace/qa-artifacts/BUG-MONIDLE/target ; W=/home/vu-dev/DEV/vr-ide/.worktrees/monitor-idle ; Q=$TEAM_WS/qa-artifacts/BUG-MONIDLE
0. Compile first: `$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$T cargo check -p vr-ide --all-targets`.
1. Red proofs by mutation (BASE-51: `cp` the file to $Q/<name>.orig, mutate with `perl -pi -e` (`{}` delimiters), run, `cp` back, `cmp`):
   a. runtime/monitor.rs `let (pin, leader) = if prose {` → `if false {` → `cargo test -p vr-ide --lib -- a_prose_path_run_is_scanned` FAILED (timeout "the prose run's scan report"; the prose tab is read as native/Unbound).
   b. mon_run.rs `if leader == Leader::Native {` → `if true {` → `-- a_prose_leader_is_scanned` FAILED (VerifierWaiting vs Started(Scan)).
   c. (finding 2) runtime/monitor.rs `let (pin, leader) = if prose {` → `let (pin, leader) = if self.env.latest_pinned_run().is_none() {` → `-- a_native_leader_tab_without_its_pin` FAILED (timeout "the unbound status": the native tab is scanned as prose).
   d. (finding 3) runtime.rs `&& s.team_grant.is_some() == (kind == Leader::Native)` → `&& s.team_grant.is_some()` → `-- the_window_hands_the_monitor` FAILED (watched (None, None, Native, true)).
   e. (finding 3) runtime.rs delete the line `o.set_monitor_source(app.ai.plugin.source.clone());` (perl `s{^\s*o\.set_monitor_source\(app\.ai\.plugin\.source\.clone\(\)\);\n}{}`) → same test FAILED (4th element false).
   f. (finding 5) mon_run.rs `self.failed_now = Some((stage, p.failures >= ATTEMPTS));` → `Some((stage, false))` → `-- the_status_names_each_hold` FAILED ("the second failure skipped the input").
   g. (finding 4) runtime/monitor.rs `*self.prose.borrow_mut() = Some((run, got.clone()));` → `{}` (no cache) → `-- a_refused_run_record_is_named` FAILED (notices.len() > 1 and/or status leaves Unreadable after the valid record is written).
2. Goldens, once, code final (COST-15): `INSTA_UPDATE=always $TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$T cargo test -p vr-ide --lib -- orch_monitor` then `git -C $W diff --stat -- crates/vr-ide/src/ui/tests/snapshots` (expected as round 0: the dim "Not watching: this window runs no team for this folder" line under the counts row; round 1 adds no rendered change to those fixtures).
3. Related: `$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$T cargo test -p vr-ide --lib -- mon_ monitor_tab orch_monitor runtime::monitor_tests i18n` (runtime::monitor_tests holds the 3 new runtime/app tests; i18n for the key scanner and en/vi parity of the 5 new keys).
4. Guard exactly: `$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$T sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'`.
5. `$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$T cargo test -p vr-ide --test remote_guard`.
6. BASE-37 replay: as round 0 (`a_prose_path_run_is_scanned…` is the user's situation; the new app-level test adds the window's tab pick of the same situation).

### Tests added / changed in round 1
- `orch::runtime::monitor_tests::a_native_leader_tab_without_its_pin_holds_and_is_never_scanned_as_prose` — finding 2 (AC-1 native unchanged, AC-2 reason).
- `orch::runtime::monitor_tests::the_window_hands_the_monitor_its_prose_team_tab_and_a_native_tab_goes_first` — finding 3, app-level through `runtime::tick` (AC-1 prose path from the window).
- `orch::runtime::monitor_tests::a_refused_run_record_is_named_with_one_notice_and_not_read_again` — finding 4 (AC-2).
- `orch::mon_run::tests::without_a_leader_nothing_is_read_or_started_and_the_status_says_no_run` — + reason carried (NoTab, Unreadable).
- `orch::mon_run::tests::the_status_names_each_hold_with_its_time_and_the_last_failure` — + skipped false/true/kept (finding 5).
- `ui::tests::orch_monitor_tests::orch_monitor_the_no_run_line_names_its_reason_and_a_skip_promises_no_retry` — findings 4, 5 in the view.
- `ui::tests::orch_monitor_tests::orch_monitor_each_state_of_the_scheduler_is_one_line_with_its_reason` — Status literal gets `skipped`, `no_run`.
- Existing native tests: `set_leader(…, Leader::Native)` (monitor_tests.rs:1006, 1081, 1090); prose helper `Leader::Prose`.

### Files changed in round 1
crates/vr-ide/src/orch/mon_run.rs, crates/vr-ide/src/orch/runtime.rs, crates/vr-ide/src/orch/runtime/monitor.rs, crates/vr-ide/src/orch/runtime/monitor_tests.rs, crates/vr-ide/src/ui/orch_monitor.rs, crates/vr-ide/src/ui/tests/orch_monitor_tests.rs, crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/vi.toml, docs/team.md. Not touched: ai/roots.rs, ai/switch.rs, ai/team_start.rs, ai/monitor_tab.rs (round-0 one-liner stays).

### Readers (BASE-47, round 1)
- `set_leader` / `set_monitor_leader` signature (+kind): callers `runtime::tick` and the monitor tests only (`grep -rn "set_monitor_leader\|\.set_leader("`).
- `Tick.leader` type: built in `runtime/monitor.rs::run_tick` and the mon_run test fixture only (`grep -rn "Tick {$"`).
- `Status` new fields: built in `MonRun::record` and the two view tests; read by `ui/orch_monitor.rs::status_text`.

### Self-review (round 1)
Checked: native path unchanged when no tab is named (pin alone → Native, as base); a native tab without a pin never reaches the prose reader; no new lock nesting (view lock released before `prose_pin`; `Shared::notice` takes only the notices mutex); notice text has no secret (a run record error names the record file only, sanitized at display by `orch_notices`); i18n literal keys, en/vi parity 5+5; no stored-format change.

## Rule compliance
unverified: tree not compiled since round 1 (D-WS2-41: no cargo; rustfmt only). Every `pass` that rests on a run is "to run at the gate" (### Tests for the gate (round 1)).
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | round 1 diff: orch/mon_run.rs, orch/runtime.rs, orch/runtime/monitor.rs, orch/runtime/monitor_tests.rs, ui/orch_monitor.rs, ui/tests/orch_monitor_tests.rs, i18n/en.toml, i18n/vi.toml, docs/team.md (all files of e91a27b); ai/roots.rs, ai/switch.rs, ai/team_start.rs not touched |
| BASE-2 | pass | no MCP/tool contract changed; `Hold`/`Step`/`Tick` are crate-internal; only additions (`Hold::NoRun`, `Tick.leader`, `Status`) |
| BASE-3 | pass | round 0 red on base (timeout at monitor_tests.rs:157); round 1 reds by mutation at the gate, one per finding (1c finding 2, 1d/1e finding 3, 1f finding 5, 1g finding 4), with the expected failure written per test |
| BASE-4 | pass | red output in notes; final related/guard output comes from the batch gate (D-WS2-41) per commands 2–5 |
| BASE-5 | pass | the one cargo run went through `run-heavy.sh` with CARGO_TARGET_DIR in qa-artifacts/BUG-MONIDLE/target; nothing left running |
| BASE-6 | pass | English code/comments/notes; no bug-history comments (reviewed diff) |
| BASE-9 | pass | run record read no-follow/owner-checked by `run_record::read`; status reasons sanitized before drawing; no secrets |
| BASE-10 | pass | only one related test ran; the gate runs the related filters + guard |
| BASE-11 | pass | round 0 BLOCKED-STEP kept below; round 1: no git write command run; a read refused by the session hook (relative glob with a slash) was re-run as a plain read of the one file; a notes-writing command was refused by the BASE-24 guard because its text quoted a git verb: nothing ran, the text was reworded |
| BASE-14 | pass | the first cargo run ran as a background task and the turn ended; no sleep loops |
| BASE-15 | pass | no process stopped; nothing of mine running |
| BASE-16 | pass | `## Reuse` table: MonRun, collector, view, harnesses, run_record reused; no parallel monitor |
| BASE-19 | pass | `## Round 1` progress lines written at start and after each step |
| BASE-20 | pass | docs/team.md: tab kind rule, status lines as a list incl. Starting, NoRun reasons, retried vs skipped, both Not watching lines; paragraphs re-wrapped (no added line over 100) |
| BASE-22 | pass | new i18n keys follow `orch_monitor.*` neighbours; tests follow `orch_monitor_*` / sentence names |
| BASE-23 | pass | entry paths each tested: prose tab (runtime + app-level), native tab with pin (existing + 2nd half of the native test), native tab without pin (new), no tab (mon_run + runtime), refused record (new) |
| BASE-24 | pass | no git index/history command run |
| BASE-25 | pass | guard command recorded verbatim for the gate (command 4); not run here by D-WS2-41 |
| BASE-32 | pass | D-WS2-36 AC-1..3 kept; D-WS2-8 one PR branch per team run kept (prose run uses its team run id); D-WS2-41 honoured (no cargo after notice) |
| BASE-34 | pass | round 0 BLOCKED-STEP not worked around; round 1: reading a persisted tool-output file under the state folder was denied, so the review was read from its source file review_BUG-MONIDLE.md that the brief names |
| BASE-35 | pass | USER rows below |
| BASE-37 | pass | the runtime prose test replays the user's situation on a build (red before, gate after); live replay of the installed vr-ide impossible (state folder off-limits) — stated in gate step 6 |
| BASE-38 | pass | rustfmt only on the 7 changed .rs files (`rustfmt --edition 2024 --config-path rustfmt.toml …`) |
| BASE-47 | pass | `## Readers (BASE-47)` (round 0) and `### Readers (BASE-47, round 1)` |
| BASE-51 | pass | copies of every round-1 file in qa-artifacts/BUG-MONIDLE/r1-orig/ before edits (+ pre-perl copies, diffed after each bulk edit); gate mutations written as cp, mutate, run, cp back, cmp |
| BASE-54 | pass | build output only in qa-artifacts/BUG-MONIDLE/target |
| BASE-55 | pass | the TUI's screen tests are the project's suite: `ui/tests/orch_monitor_tests.rs` renders the view (2 new tests) |
| COST-1 | pass | cargo through run-heavy.sh |
| COST-3 | pass | no polling loops of my own; waited on the background task's notification |
| COST-8 | pass | edits with Edit; bulk edits with perl using brace delimiters and line-number guards, each followed by diff against its copy; no python heredoc edits |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set adds `runtime::monitor_tests` and `i18n` (files that name the changed files: monitor_tests.rs for monitor.rs/runtime.rs, i18n_tests for the toml files) |
| COST-13 | pass | scratch only in qa-artifacts/BUG-MONIDLE/ |
| COST-15 | pass | goldens regenerated once at the gate after code final (command 2) |
| COST-16 | pass | test output piped through tail; full output in the task output file |
| COST-26 | pass | only related tests (one test so far) |
| COST-31 | pass | `## Self-review` section |
| COST-37 | pass | every compiler command through run-heavy with the brief's target dir |
| COST-38 | pass | batch mode per D-WS2-41: `### Tests for the gate (round 1)` lists each test, its finding and the mutation that reds it |
| COST-39 | pass | the red run left no process (run-heavy reported none; the fake claude never started on base logic) |
| AC-1 | pass | prose path scanned on the cadence (round 0 tests) and reached from the window (`the_window_hands_the_monitor_its_prose_team_tab…`); native path unchanged: a native tab without a pin holds (`a_native_leader_tab_without_its_pin…`) — green at the gate |
| AC-2 | pass | one line per hold with its real reason: NoRun names no tab / native not running / no plugin source / no run record / record unreadable (warning, one notice); a failure says retried or skipped; `orch_monitor_the_no_run_line_names_its_reason…`, `a_refused_run_record_is_named…` + round-0 view tests — green at the gate |
| AC-3 | pass | the new tests drive the real MonitorLoop/MonRun (and `runtime::tick` with a real App) with FakeClock and the prose fixture (markdown board, leader + subagent transcripts, run record) |
| USER-4 "vr-ide stays self-contained — never change other applications or system settings" | pass | the fix reads the run record and the monitor store only; no other application or system setting is touched |
| USER-13 "vr-ide code is the primary decision maker" | pass | the tab kind, which tab is watched, the gates, the pin, the hold reason, retry vs skip are decided in code; the kind follows the tab, not the pin |
| USER-20 "Rust builds never run in parallel and never per task" | pass | two queued `cargo test` invocations of one test through run-heavy (heavy_slots 1) as the brief's Commands line directed (the first stopped at a compile error); no cargo after D-WS2-41; everything else waits for the batch gate |
| USER-21 "never name the user's other projects, customers, hosts" | pass | notes, tests and fixtures use only vr-ide and neutral names (acme_shop, PROSE_SESSION); the three repo keys are not mapped to folders |
n-a: BASE-7 (no commit) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-12 (no other repository written) · BASE-13 (no untracked file deleted) · BASE-18 (no sub-agents started) · BASE-21 (no secret in any output) · BASE-26 (no rewrite in another stack) · BASE-27, BASE-30 (no shared database or demo data) · BASE-28 (no third-party code changed) · BASE-29, BASE-41 (no user browser or credentials) · BASE-31 (no container) · BASE-33 (no other system's state relied on) · BASE-36 (single app) · BASE-39 (no schema change: monitor.json unchanged) · BASE-40 (no outward write) · BASE-42 (no test runner settings changed) · BASE-43 (no access rule) · BASE-44 (no fake data adapter flow; the fake claude is unchanged) · BASE-45 (AC text kept in the brief's D-WS2-36; no new criterion) · BASE-46 (no runtime evidence claimed yet; gate produces it) · BASE-48 (no machine state reported beyond the coordinator's evidence, quoted as given) · BASE-49 (no installed program probed) · BASE-50 (developer, not a verifier) · BASE-52 (closes no user request split) · BASE-53 (no stored last-known server value) · COST-2 (developer role tests only) · COST-4 (no full suite) · COST-5 (no browser/server/watcher started) · COST-6 (no web sweep; TUI view covered by render tests) · COST-7 (no API data/browser) · COST-11 (no e2e command in the profile for this) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14 (no CI or deploy wait) · COST-17 (no golden merge conflict) · COST-18 (no full run) · COST-19, COST-20, COST-21, COST-24 (qc rules) · COST-23 (no run over 30 min) · COST-25 (no load generator) · COST-28 (no flake seen) · COST-30 (reviewer rule)

Round 1: DONE (batch mode per D-WS2-41: mutation reds, goldens, related tests, guard and remote_guard to run at the gate, commands in ### Tests for the gate (round 1))
