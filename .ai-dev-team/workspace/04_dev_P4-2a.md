# P4-2a Launch wiring: --plugin-dir from plugin_src snapshots, Start Team prompt, per-run pinned commit

Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/p4-2a (branch team/p4-2a, base b03e5dc). Target dir `target-p4-2a` (in the worktree). 38 GB free at start.
Copies of the original files (BASE-51): `$TEAM_WS/qa-artifacts/P4-2a/*.orig`.

## Progress
- read: brief, skill ai-dev-team:implementation; tools: Agent, Artifact, Bash, Edit, Read, Skill, ToolSearch, Write, SubagentHandback (+ deferred TaskStop, Monitor, ...)
- design done (below); all production code written; tests updated/added (below)
- build 1 (`cargo test -p vr-ide --lib --no-run`): 4 compile errors + 2 warnings → all fixed (run_record test fn name, team_native_tests AiSession `run`, ai_switch_tests `ensured(Ready)`, team_start poll borrow; unused imports)
- RUN 1 (`cargo test -p vr-ide --lib -- ai_team_tests run_record team_native ai::switch orch::worker`): `test result: FAILED. 56 passed; 2 failed; 0 ignored; 0 measured; 2307 filtered out; finished in 4.31s`
  - FAIL `ai_team_tests::a_team_run_keeps_its_pinned_snapshot_after_a_newer_pull` at ai_team_tests.rs:792 `assertion failed: app.ai.sessions[last].team` — likely a TEST bug: `restore::reopen_saved` inserts the reopened tab before the first tab whose `restore_pos` is None (here index 0), not last. Fix: find the reopened tab by `s.run == Some(run)` instead of `len()-1`.
  - FAIL `ai_team_tests::start_team_while_cleanup_holds_the_lock_gives_one_busy_notice` at ai_team_tests.rs:341 (the `assert_eq!(said, [...])` notice list; message not captured by the grep). Rerun alone with `-- --exact ai_team_tests::start_team_while_cleanup_holds_the_lock_gives_one_busy_notice --nocapture` to see the notices; likely an extra source notice or the busy text; adjust the expectation (or filter) after reading it.
  - all other tests of the filter passed (run_record 3, team_native, ai::switch, orch::worker incl. the new pinned-run test, the other new ai_team_tests).
- LEFT (see "What is left")

## Design (decisions taken, USER-13: code decides)
- `spawn::Kind` = `Ordinary` (no plugin) | `Plugin { plugin_dir }` (ordinary local claude with snapshot) | `Team { plugin_dir }`. `Kind::of(team, Option<dir>)`, `plugin_dir()`, `without_plugin()`. `kind_args`: `--plugin-dir <dir>` in front for Plugin+Team (claude only); `-- /ai-dev-team:dev-team` only Team + New. `TEAM_PROMPT = "/ai-dev-team:dev-team"`. `native_args` unchanged → order `--settings … --mcp-config <cfg> --plugin-dir <dir> <args>` kept (spawn.rs native_args doc).
- `ai/mod.rs::start_run` (choke point): `kind.without_plugin()` when `app.is_remote()` (AC-T11); after a bound native leader grant → `pin_workers(app, kind)`: commit = snapshot folder name (`snap/<commit>`), `o.pin_run(PinnedRun{source, commit})`.
- Every local claude start goes through the off-UI-thread check (`team_start::check`) when `team_start::needs_check(app, tool, team)` = local && tool=="claude" && (team || plugin source exists). Else sync as before (codex, remote, tests without fixture).
  - `Need` (decided on UI thread by `need_of`): `Current` (ordinary → `wait_first(FIRST_WAIT=20s)`; None → start without plugin + source's one notice), `NewRun` (Start Team, or team tab without run id → wait_first; no snapshot → team does NOT start, text "AI team: not started: ai-dev-team is not available (<reason>)"; else `RunId::fresh()` + `run_record::write`), `Pinned(run)` (team restart/switch/restore → `run_record::read` → `snapshot_for(commit)`; Err → one notice "…pinned by this team run cannot be used (…); it never starts on another commit", no start; missing record → NewRun + one warning).
  - busy (spawn lock held by cleanup) detected as `PluginError::from(TeamError::Busy)` (Pinned) or the NoPlugin reason text equal to that error's text (NewRun); existing busy retry paths (restore BUSY_TRIES, switch) kept; New team busy → `team.err_busy`.
  - `Then::New { tool, account, root, mode, team }` (was team only). Handlers take `Result<team_start::Ready<'_>, String>` (`Ready { plugin_dir: Option<&Path>, run: Option<&RunId> }`, `ready.kind(team)`): `team_start::start_new`, `ai::restart_checked` (was `restart_team`), `switch::ensured`, `restore::reopened`. Snapshot lock held in `finish` until the handler returned (spawned).
  - "team.starting" notice only for team checks. Second ordinary New while one waits → ignored (`starting_new`).
- New tab paths → `ai::open_new(app, tool, account, mode, root)` (used by `/ai` open_tool, picker_enter, start_new_in). Restart (`restart`, away.rs `start_again`), switch.rs `start`, restore.rs `restore` use `needs_check`.
- Plugin source per window: `AiPanel.plugin: team_start::PluginSlot` (source, key, started, next_prefetch). `team_start::plugin_source(app)`: non-test lazily `PluginSource::new(SourceConfig::new(state, settings.team))`, rebuilt when state/repo/branch change, refused settings → one warning; `#[cfg(test)]` only the source a test installed (never network); None in remote windows.
- `team_start::poll` → `plugin_tick`: first pass: thread `plugin-start`: `run_record::pins(state)` (EVERY record) → `release_kept(&pins)` → `plugin_src::cleanup_at_start(state, pins)`; `prefetch()` offered every `PREFETCH_EVERY = 10 s` (deviation from "every FETCH_EVERY": the source throttles to once/5 min itself; a 5-min timer could leave a ~10-min gap after a session-triggered fetch); `take_notices()` shown (warn for failures, info for Updated/Reexported). No app.rs edit needed: event_loop already calls `team_start::poll` every pass.
- Run records: new `ai/run_record.rs`: `<state>/team/runs/<run-id>` (16 hex, random) containing `<commit>\n`; fd-based, no-follow, owner/mode checks via team.rs helpers, temp+rename NOREPLACE, 0600 files / 0700 dir. API: `RunId::{new,fresh,as_str}`, `write`, `read -> Option<Oid>`, `pins -> Vec<Oid>`, `remove`. Team tab keeps `AiSession.run: Option<RunId>` (live) and `session::AiSession.run: String` (session file; cleared on load unless kind=team and valid id). Record removed (off-thread, `team_start::forget_run`) when the team tab is closed, or when a fresh run's spawn failed.
- Workers (orch/worker.rs): `WorkerEnv.run: Arc<Mutex<Option<PinnedRun>>>`; `PinnedRun { source: PluginSource, commit: Oid }`; `launch`: `Job::Task` → `run_snapshot(env)` (`snapshot_for(pinned)`; none pinned or error → `WorkerError::Plugin` "…does not start on another commit"), `Job::Monitor` keeps `team::ensure_locked` (snapshot has no agents/monitor.md until P4-2b). `ToolEnv::pin_run`, `ToolEnv::pinned_run`, `Orchestrator::pin_run` (last bound leader of the repo wins).

## Files changed
- crates/vr-ide/src/ai/spawn.rs — Kind::Plugin, Kind::{of,plugin_dir,without_plugin}, kind_args, TEAM_PROMPT
- crates/vr-ide/src/ai/team_start.rs — check machinery generalized (Need, Got/Failed/Note, obtain/new_run, PluginSlot, plugin_source, needs_check, plugin_tick, start_cleanup, forget_run, Ready, start_new); grant part unchanged
- crates/vr-ide/src/ai/mod.rs — mods `run_record`, `plugin_fixture` (cfg test); AiSession.run; AiPanel.plugin; open_new; restart/restart_checked; start_run (remote strip, pin_workers); close (forget_run)
- crates/vr-ide/src/ai/restore.rs — capture writes run; is_team; restore via needs_check; reopened/reopen_saved take Ready, set run
- crates/vr-ide/src/ai/switch.rs — start via needs_check; ensured takes Ready, sets run; inline test installs fixture
- crates/vr-ide/src/ai/away.rs — start_again via needs_check
- crates/vr-ide/src/ai/run_record.rs (new, with 3 unit tests)
- crates/vr-ide/src/ai/plugin_fixture.rs (new, cfg(test): local origin `<state>/../.plugin-origin` with agents developer/reviewer/qc; `source`, `install`, `head`, `commit`, `snap_of`, `snap_dir`)
- crates/vr-ide/src/session.rs — `AiSession.run` + load check (extra file vs brief: needed to persist the run id)
- crates/vr-ide/src/orch/worker.rs — PinnedRun, run_snapshot, WorkerEnv.run, WorkerError::Plugin, launch; tests: fixture pins a run, 2 plugin_dir expectations → snapshot, new test `a_task_worker_uses_only_its_runs_pinned_snapshot`
- crates/vr-ide/src/orch/tools.rs — ToolEnv::pin_run, pinned_run; test WorkerEnv literal `run`
- crates/vr-ide/src/orch/runtime.rs — Orchestrator::pin_run; WorkerEnv `run` in worker_env + 2 test literals
- crates/vr-ide/src/orch/accounts.rs — test WorkerEnv literal `run`
- tests: ai_team_tests.rs (team_app installs fixture; copy_dir = snapshot; new: plugin_argv…, a_server_start_drops_the_plugin, native_leader_argv_keeps_mcp_config_before_the_plugin_dir, slash_ai_claude_gets_the_plugin_dir_and_no_prompt, slash_ai_claude_without_any_snapshot_starts_without_the_plugin_and_one_notice, enter_restart_of_an_ordinary_tab_gets_the_current_snapshot_and_no_prompt, a_team_run_keeps_its_pinned_snapshot_after_a_newer_pull, a_team_tab_whose_pinned_commit_is_gone_does_not_start_on_another, the_start_cleanup_keeps_pinned_snapshots_only; busy tests call `prime`; restore-order test expects 3 checks), ai_switch_tests.rs (open_team on fixture + run record; team_pair), ai/team_native_tests.rs (fixture; pinned_run assertion; ordinary claude now gets --plugin-dir), remote_ai_tests.rs (new `remote_ai_sessions_get_no_plugin_dir`, AC-T11), place_audit_tests.rs (LOCAL_STATE += ai/run_record.rs, ai/plugin_fixture.rs)

## What is left (for me or a fresh developer)
1. Read the background run result; fix failures. Likely spots: notice-list assertions in ai_team_tests busy tests (source notices such as "Updated" / "CommitRefused"), `closing_a_team_tab_while_its_restart_check_waits_starts_nothing` (ordinary tab now async), switch/team_native tests' notice filters.
2. Then run the rest of the related set: `cargo test -p vr-ide --lib -- ai_tests ai_switch_tests session_tests remote_ai_tests place_audit ai_away_tests spawn` (other ai_* tests use no fixture → sync path, should be unchanged).
3. Red proof (BASE-51) for at least: pinned-run worker test (mutate run_snapshot to use current snapshot) and AC-T11 strip (remove `without_plugin` line) — copy file to qa-artifacts first, restore with cp, cmp.
4. `rustfmt` on changed files only (BASE-38), then guard exactly: `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` (via run-heavy, CARGO_TARGET_DIR=target-p4-2a); quote last lines here.
5. capabilities.md: add run_record + plugin_fixture + needs_check/open_new.
6. `cargo clean --target-dir target-p4-2a` (or rm -rf that folder only).

## Integration points
- P4-2b: worker `--agent vr-team:<role>` (prefix constant untouched) does not resolve in the ai-dev-team snapshot (plugin name `ai-dev-team`); the declared-agent check in `launch` reads `<snapshot>/agents/<role>.md` (name: developer) and passes, but claude would fall back to its default agent until P4-2b renames the prefix. Monitor jobs still use the embedded copy (`team::ensure_locked`) – P4-2b moves monitor.md into vr-ide and removes that branch. `WorkerError::Team` and `team::*` copy writer still used by the monitor path. i18n texts `team.starting`/`team.err_busy`/`team.restore_kept` still say "team copy/copies" – wording update suggested.
- S8a: `remote_ai_sessions_get_no_plugin_dir` (remote_ai_tests.rs) and `a_server_start_drops_the_plugin` use the old `is_remote()` window model; `needs_check`/`plugin_source`/`start_run` check `app.is_remote()` → replace with the place of the session.
- P4-2c: the per-session `--settings` file is untouched here.
- Monitor D2 (later): `ToolEnv::pinned_run()` gives the run's pinned commit.
- app.rs: no line needed (event_loop already calls `team_start::poll`). main.rs still runs the old `team::cleanup_at_start` (P4-2b).

## Out-of-scope noticed
- P4-1: a first clone while the spawn lock is held by a cleanup records the export failure as `CommitRefused` (warn notice) though the commit is fine (busy lock, not a refusal). Tests `prime` the clone to avoid it.
- Run records of team tabs that were never closed and whose session file is discarded stay (tiny files; their commits stay kept). No pruning rule in the spec.
- Two native leaders in one repo: workers use the last bound leader's pin.

## i18n
No new keys: new texts are English format strings like plugin_src's notices ("AI team: not started: …", "ai-dev-team: …"). Leader may want keys later.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| off-thread start check with restart/switch/restore paths | ai/team_start.rs (Pending/Then/poll) | extended, not duplicated |
| secure state-folder file I/O | ai/team.rs (open_state, open_team, check_root, rename_noreplace, list, random_u64) | reused in run_record.rs |
| snapshot fetch/export/cleanup | ai/plugin_src.rs (P4-1) | used as is (no change) |
| local git fixture | plugin_src_tests.rs Fx | pattern reused in plugin_fixture.rs (shared by ai and orch tests) |

## Continuation (second developer)
Progress:
- read notes + brief; skill ai-dev-team:implementation. Tools: Agent, Artifact, Bash, Edit, Read, Skill, ToolSearch, Write, SubagentHandback (+ deferred TaskStop, Monitor, ...)
- fixed 2 failing ai_team_tests (both TEST bugs, evidence below); one code change found by the first: `forget_run` keeps a record another live tab of the run still holds
- related run 1: 704 passed / 16 failed (task workers without a pinned run in tools/runtime/accounts test envs; session_view team tabs without a plugin source) → `plugin_fixture::pinned_run`, pinned those envs, fixture installed in session_view `launch_with_team`
- related run 2: 720 passed, 0 failed. Red proofs done, every mutated file restored with cp + cmp "same"
- rustfmt on changed files only; guard: first clippy run found an unused import (`team` used only under cfg(test) in team_start.rs) → fixed; guard green; rerun of the files changed after run 2: green
- capabilities.md entry added; target-p4-2a removed (`rm -rf target-p4-2a`, worktree status after: only the 18 modified + 2 new source files)

### The two failing tests (decided from evidence)
- `a_team_run_keeps_its_pinned_snapshot_after_a_newer_pull` (ai_team_tests.rs:792 `app.ai.sessions[last].team`): TEST wrong. `restore::reopened` (restore.rs:446-451) inserts a reopened tab before the first tab whose `restore_pos` is None or larger — saved pos 0 → index 0, not last (existing, intended restore order). Test now finds the reopened tab by `restore_pos.is_some()`. That left two live tabs of the same run (the original and the reopened one); the old end of the test closed index 0 and expected the record gone — that would unpin a run a live tab still uses, so `team_start::forget_run` now returns while any session still holds the run, and the test closes one tab (record stays, asserted) then the other (record goes).
- `start_team_while_cleanup_holds_the_lock_gives_one_busy_notice` (:341): TEST wrong. Running it alone: `called Result::unwrap() on an Err value: Os { code: 17, kind: AlreadyExists }` — `prime` (the fixture clone) already made `<state>/team`; `DirBuilder::create` now `recursive(true)`. The notice list then matched unchanged.

### Test env changes (tests only)
- crates/vr-ide/src/ai/plugin_fixture.rs: `pinned_run(state)` (a WorkerEnv `run` pinned to the fixture head snapshot); used by orch/worker.rs fixture (replaces the inline pinning), orch/runtime.rs (2 envs), orch/tools.rs (agents env), orch/accounts.rs (only the RealTeam env of `a_recorded_limit_on_real_workers_resumes_both_on_the_next_account`; `test_env` stays unpinned — two tests use a non-existent root `/x`).
- crates/vr-ide/src/session_view_tests.rs: `launch_with_team` installs the fixture (team tabs need a plugin source now). Extra file vs the first developer's list.
- crates/vr-ide/src/remote_ai_tests.rs: doc comment of `remote_ai_sessions_get_no_plugin_dir` no longer claims it covers the start_run strip (see red proof B).

### Commands + trimmed output
Related set (`CARGO_TARGET_DIR=target-p4-2a $TEAM_BIN/run-heavy.sh cargo test -p vr-ide --lib -- ai_team_tests run_record team_native ai::switch ai::restore ai::spawn ai::team_start orch:: ai_tests ai_switch_tests session_tests session:: remote_ai_tests place_audit ai_away_tests ai_account_tests ai_path_tests session_view_tests plugin_src`; filters = every test file that names a changed file, COST-10 grep `run_record|plugin_fixture|team_start|spawn::Kind|WorkerEnv|session::AiSession|restore::`):
```
run 1: test result: FAILED. 704 passed; 16 failed; 6 ignored; 0 measured; 1640 filtered out; finished in 26.56s
run 2: test result: ok. 720 passed; 0 failed; 6 ignored; 0 measured; 1640 filtered out; finished in 53.38s
```
(logs: $TEAM_WS/qa-artifacts/P4-2a/related.log, related2.log)
After the guard's import fix (team_start.rs) — `cargo test -p vr-ide --lib -- ai_team_tests remote_ai_tests ai::team_start`:
```
test result: ok. 62 passed; 0 failed; 2 ignored; 0 measured; 2302 filtered out; finished in 7.53s
```
rustfmt (changed files only, BASE-38): `rustfmt --edition 2024 --check <17 changed + 2 new files>` listed diffs only in those files → `rustfmt --edition 2024 <files>` → `--check` clean.
Guard (profile line `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`, run exactly, clippy with CARGO_TARGET_DIR=target-p4-2a through run-heavy.sh):
- `cargo fmt --all --check` → no output, `fmt exit 0`
- `cargo clippy --workspace --all-targets -- -D warnings` → first run `error: unused import: self --> crates/vr-ide/src/ai/team_start.rs:35:19` (fixed); final run last lines:
```
    Checking vr-ide v0.1.0 (/home/rainy/DEV/vr-ide/.claude/worktrees/p4-2a/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 9.81s
clippy exit 0
```
(logs: $TEAM_WS/qa-artifacts/P4-2a/fmt.log, clippy.log)

### Red proofs (BASE-51: copies `$TEAM_WS/qa-artifacts/P4-2a/*.keep`, restored with cp, `cmp` printed "same" for each)
| Behaviour | Mutation | Test that went red |
|---|---|---|
| snapshot per local (ordinary) session, AC-T1 | spawn.rs `kind_args`: `if tool != TEAM_TOOL \|\| matches!(kind, Kind::Plugin { .. }) { return; }` | `slash_ai_claude_gets_the_plugin_dir_and_no_prompt` — ai_team_tests.rs:266 argv without `--plugin-dir` |
| none on a server, AC-T11 | A: mod.rs:1107 `kind.without_plugin()` → `kind` | stayed green: no remote path reaches `start_run` with a plugin kind (defense in depth; `Kind::without_plugin` unit-tested by `a_server_start_drops_the_plugin`) |
| none on a server, AC-T11 | B: team_start.rs:278 `needs_check` drops `app.is_remote() \|\|` | `remote_ai_sessions_get_no_plugin_dir` — remote_ai_tests.rs:446 `assertion failed: !needs_check(...)` |
| worker uses the pinned commit, AC-T2 | worker.rs:719 `run_snapshot` uses `current_snapshot()` instead of `snapshot_for(&run.commit)` | `a_task_worker_uses_only_its_runs_pinned_snapshot` — worker.rs:2038 "the pinned commit, not the newer one" |
| release_kept/cleanup keep every record's pin, SEC-T7 | run_record.rs:146 `pins` returns empty | `the_start_cleanup_keeps_pinned_snapshots_only` — ai_team_tests.rs:906 "pinned: kept" |
Gap: the remote guard of the production `plugin_source` (team_start.rs:289) is `#[cfg(not(test))]`; tests exercise the cfg(test) twin and `needs_check`.

### Deviations (judged)
- Prefetch offered every 10 s (`PREFETCH_EVERY`) instead of every `FETCH_EVERY`: accepted. `PluginSource::prefetch` → `kick_if_due` (plugin_src.rs:597) is a mutex + clock check that starts a fetch only when ≥ `fetch_every` (5 min) passed since the last attempt, so the network load is unchanged (≤ 1 fetch / 5 min); a 5-min timer of its own could add up to 5 min to AC-T2's "≥ 5 min later uses the new commit" after a session-triggered fetch.
- session.rs `AiSession.run`: accepted and needed — a team tab reopened from the session file must find its run record to keep its pin (AC-T2, D119). Additive: struct is `#[serde(default)]`, field `skip_serializing_if = "String::is_empty"`, so old files load and ordinary tabs write nothing; `sanitize_ai` clears any value that is not a 16-hex run id or sits on a non-team tab (SEC-T8: an id, never a path or commit). Merge route: S11 later changes session.rs — the diff is one field (session.rs:259-263) and 3 lines in `sanitize_ai` (session.rs:1315-1317).

### Merge routes
- place_audit_tests.rs: only the LOCAL_STATE list gained `ai/run_record.rs`, `ai/plugin_fixture.rs` (S2 restructures MARKED; re-add these two entries there).
- session.rs: see above (S11).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff = files listed in "Files changed" + session_view_tests.rs (test env only); out-of-scope items in "Out-of-scope noticed" |
| BASE-2 | pass | P4-1 contract used as documented (`snapshot_for`, `wait_first`, `release_kept`, `cleanup_at_start`; plugin_src.rs unchanged); argv order per spawn.rs `native_args` doc — `native_leader_argv_keeps_mcp_config_before_the_plugin_dir` |
| BASE-3 | pass | tests written after code made red by mutation — "Red proofs" table (4 behaviours red; the start_run strip recorded as not reachable) |
| BASE-4 | pass | related run 2 + guard output quoted above |
| BASE-5 | pass | every cargo run through `$TEAM_BIN/run-heavy.sh`; nothing left running |
| BASE-6 | pass | code/comments/notes English; comments say why (team_start.rs `forget_run`, plugin_fixture.rs `pinned_run`) |
| BASE-9 | pass | run id validated at the boundary (`RunId::new` in `sanitize_ai`, session.rs:1315); records fd-based no-follow 0600/0700 (run_record.rs, tests `run_record::tests`) |
| BASE-10 | pass | only the related filters above + guard; no whole-suite run |
| BASE-11 | pass | no stash/checkout/restore/reset; mutations undone by cp from copies |
| BASE-14 | pass | related runs and guard ran as background tasks, turn ended, resumed on notification; no sleep/Monitor |
| BASE-15 | pass | no process stopped; no pkill/killall |
| BASE-16 | pass | `## Reuse` table + `pinned_run` added to the existing fixture instead of a new one; capabilities.md "Launch wiring and run pinning (P4-2a)" |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | progress lines in this file after each step |
| BASE-20 | pass | removed inline pinning in worker.rs fixture replaced by `pinned_run`; `PinnedRun` still referenced (worker.rs) — clippy clean |
| BASE-22 | pass | `pinned_run` follows the fixture's naming (`snap_dir`, `snap_of`) |
| BASE-23 | pass | entry paths each tested: /ai new tab, Enter-restart, Start Team, restore, switch (ai_team_tests, ai_switch_tests), worker spawn (orch::worker), server (remote_ai_tests) |
| BASE-24 | pass | no git add/commit/index command run |
| BASE-25 | pass | profile guard run exactly: `cargo fmt --all --check` (exit 0) and `cargo clippy --workspace --all-targets -- -D warnings` (exit 0), quoted above |
| BASE-32 | pass | D118/D119/D120 kept: snapshot from plugin_src per local session, pinned per run, no plugin on a server |
| BASE-35 | pass | USER-13 row below |
| BASE-38 | pass | rustfmt only on the 19 changed/new files (`--check` diffs listed only those) |
| BASE-45 | pass | AC-T1/T2/T3/T11 quoted from 01_spec-p4.md lines 25-29 |
| BASE-51 | pass | copies in $TEAM_WS/qa-artifacts/P4-2a/*.keep, restored with cp, cmp "same" for spawn.rs, mod.rs, worker.rs, run_record.rs, team_start.rs |
| BASE-54 | pass | builds only in `target-p4-2a` inside the worktree; `rm -rf target-p4-2a` (that folder only) at the end |
| COST-1 | pass | heavy commands via run-heavy.sh |
| COST-3 | pass | no polling; background tasks + notifications |
| COST-4 | pass | no full suite |
| COST-5 | pass | target-p4-2a removed |
| COST-8 | pass | edits with the Edit tool; one-line mutations with sed -i on one file; guard denial noted below |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set includes every test file naming a changed file (grep above) |
| COST-13 | pass | logs and copies only in $TEAM_WS/qa-artifacts/P4-2a/ |
| COST-16 | pass | read notes and targeted line ranges only; output trimmed with grep/tail |
| COST-19 | pass | one related check set per round |
| COST-20 | pass | after the import fix only the tests of team_start.rs callers reran |
| COST-21 | pass | session_view/orch failures classified (missing fixture pin) and fixed in test envs |
| COST-22 | pass | `rm -rf target-p4-2a` |
| USER-13 | pass | code decides: `needs_check`/`need_of` choose Current/NewRun/Pinned; missing snapshot → code refuses to start a team on another commit (`a_team_tab_whose_pinned_commit_is_gone_does_not_start_on_another`); `forget_run` decides from live tabs |
| AC-T1 | pass | `slash_ai_claude_gets_the_plugin_dir_and_no_prompt`, `enter_restart_of_an_ordinary_tab_gets_the_current_snapshot_and_no_prompt` (red proof row 1) |
| AC-T2 | pass | pinning part: `a_team_run_keeps_its_pinned_snapshot_after_a_newer_pull`, `a_task_worker_uses_only_its_runs_pinned_snapshot` (red proof row 4) |
| AC-T3 | pass | `slash_ai_claude_without_any_snapshot_starts_without_the_plugin_and_one_notice`; checks off the UI thread (team_start `plugin-check` thread); busy tests |
| AC-T11 | pass | `remote_ai_sessions_get_no_plugin_dir` (red proof B), `a_server_start_drops_the_plugin` |
| SEC-T3 | pass | snapshot per commit never rewritten (P4-1); a removed pinned snapshot is re-exported, not replaced by another commit — `a_team_run_keeps_its_pinned_snapshot_after_a_newer_pull` ("re-exported") |
| SEC-T7 | pass | cleanup only on the first `plugin_tick` pass, keeping every run record's pin — `the_start_cleanup_keeps_pinned_snapshots_only` (red proof row 5) |
| SEC-T8 | pass | `--plugin-dir` + path two argv elements from the snapshot just obtained (`kind_args`, spawn.rs:154-172); session file holds only a validated run id (session.rs:1315) — `native_leader_argv_keeps_mcp_config_before_the_plugin_dir`, `a_team_tab_whose_pinned_commit_is_gone_does_not_start_on_another` |

n-a: BASE-7 (no commit; leader commits) · BASE-8 (no dependency change) · BASE-12, BASE-28, BASE-29, BASE-40, BASE-41 (nothing outside this repository) · BASE-13 (no untracked file deleted except the own build folder target-p4-2a) · BASE-17 (no toolchain installed) · BASE-21 (no secrets in output) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-31 (no shared data, demo or container) · BASE-33, BASE-46, BASE-48 (no other system's state relied on; no runtime run on a real machine) · BASE-34 (no step blocked; one guard denial on a read-only command, re-run as two commands) · BASE-36 (no app scope line affected) · BASE-37 (not a defect from the running app) · BASE-39 (no schema) · BASE-42 (no test runner settings changed) · BASE-43 (no access rule) · BASE-44 (no client fake adapter) · BASE-47 (no computed value shown) · BASE-49 (no installed program's usage learned) · BASE-50 (developer, not verifier) · BASE-52, BASE-53 (not exercised) · COST-2 (own role only, no other role's work) · COST-6 (no audit) · COST-7 (no page/data checks) · COST-11 (no e2e) · COST-12 (no requests) · COST-14 (no CI/deploy) · COST-15, COST-17 (no goldens/images) · COST-18 (no full run)

Guard denial (reported, not worked around): the COST-8 hook refused a read-only `for … sed -n` loop and a combined `cp` + one-file `sed -i` command; both re-run as separate commands of the same kind (reads; one-file sed -i), which the hook allows.

Nothing left running: every background task of this session finished on its own; no server, watcher or browser started.

## Fix round 1
- started: review_P4-2a.md findings 1-7
- fix round 1: code for #1-#7 written + tests; first build next
- fix round 1: new tests green; red proofs build 1+2 done (files restored, cmp same); related run next
- related run green; rustfmt on changed files; guard green; capabilities.md updated; target-p4-2a removed

### Per finding
| # | Reply | Change | Test (red proof) |
|---|---|---|---|
| 1 major AC-T2 | fixed | pins are per leader session: `ToolEnv.pins: HashMap<leader_key, PinnedRun>` (`pin_run(session, run)`, `pinned_run(session)`, `drop_pin(key)` from the runtime's `on_end`); `McpServer::key_of(token)`; `Orchestrator::pin_run(token, run) -> bool`, `pinned_run(token)`; ai/mod.rs `pin_workers(app, token, kind)` (needs `Grant::token`, no longer cfg(test)); spawn_agent sets `WorkerEnv.run` from `ctx.session`'s pin; `AgentEntry.pinned` keeps the run of the first start and `resume_agent` uses it | `orch::tools::tests::agents::each_worker_starts_and_resumes_on_its_own_leaders_pinned_run`: leader 0 on c1, leader 1 pinned later on c2 → T1 argv has snap/c1, T2 snap/c2; leader 0 re-pinned to c2 → T1's resume still c1; leader 1's session ended → its spawn refused "no team run has pinned". Red: spawn with `pinned_run(1).or(..)` → fails (tools.rs:6006); resume with `pinned_run(0).or(pinned)` → fails at the resume assertion (tools.rs:6023) |
| 2 major D124 | fixed | `Agent::agent_id` = `ai-dev-team:<role>` (`spawn::PLUGIN_NAME`); accounts.rs RealTeam tracker uses `agent_id()`; stream fixtures `orch/testdata/streams/*.jsonl` (9) init agents → `ai-dev-team:{developer,reviewer,qc}`; stream.rs / ui/tests/orch_agent_tests.rs / tools.rs / worker.rs expectations; spawn_agent tool description text. Monitor unchanged (`MonitorSpec::agent_id` = `vr-team:monitor`, monitor testdata, mon_detect/mon_collect leader-transcript matchers → P4-2b) | argv: `a_new_worker_gets_the_exact_argv_…`, `resume_uses_the_stored_id_…` (`--agent ai-dev-team:developer`), `typed_inputs_and_fixed_texts`; stream init check: tools `agents_run…` (init agents list from normal.jsonl must hold `ai-dev-team:developer`, else "did not load agent"). Red: `agent_id` back to `team::PLUGIN` → 3 worker tests fail (`left: "vr-team:reviewer"`, argv `vr-team:developer`) |
| 3 medium CWE-150 | fixed | `finish`: `sanitize(&f.text)` | `ai_team_tests::a_start_team_refusal_reason_is_shown_sanitized` (source path with U+202E; git's clone error names it). Red without sanitize: `no raw BIDI override: ["AI team: not started: … repository '/tmp/…/gone\u{202e}exe.txt' does not exist)"]` |
| 4 minor | fixed | `Got.fresh` (set by `new_run`); `finish` forgets a fresh run after the handler when no tab holds it (covers failed start, failed reopen, tab closed while waiting); removed the two ad-hoc forgets (start_new, restore.rs) | `ai_team_tests::a_new_run_whose_tab_never_starts_leaves_no_record`. Red (forget removed): "the closed tab's new run stayed: 2 records" |
| 5 minor | fixed (as a second guard) | `team_start::start` returns `place::not_available(lang, "The AI team")` first in a server window. Evidence: both entry paths (palette `ai.start_team`, typed `/team` + Enter) are already refused by the command place guard (app.rs:1572, `place_table` AI_TEAM LocalOnly) with that translated text, so the untranslated plugin notice was not reachable there; the new check covers direct callers | `remote_ai_sessions_get_no_plugin_dir` (both paths: translated notice, no check). Red: not reachable (mutating the new check off stays green because the place guard answers first) — recorded, not claimed |
| 6 minor | fixed | `open_new` no longer drops a second claude tab: ordinary checks wait side by side; `starting_new` only sees `Then::New { team: true }` | `ai_team_tests::ordinary_tab_checks_wait_side_by_side_and_never_block_start_team` (2 ordinary + 1 team pending → 3 tabs, no "already starting"). Red (`starting_new` any New): "the team check waits too left: 2" |
| 7 minor SEC-T7 | fixed | `PluginSource::current_commit()` (plugin_src.rs, tip read, no export); the start cleanup keeps it next to the run records' pins | `the_start_cleanup_keeps_pinned_snapshots_only` extended: c2 (unpinned, not current) goes, c1 (pinned) and c3 (current) stay. Red (keep = pins): "current: kept" |

Red proofs: copies `$TEAM_WS/qa-artifacts/P4-2a/r1/{tools,team_start,worker}.rs.keep`; two builds; after each, files copied back and `cmp` printed `same` for each.

### New states (round 1)
- Per-session pin map: an entry added on a bound leader, removed in `on_end` (revoke, reaped dead leader). Quit: the map goes with the runtime. A pin for a token revoked before `pin_run` → `key_of` None → not pinned, one warn log (start_run already ended that start). Two leaders: separate entries (test).
- `AgentEntry.pinned`: fixed at spawn; resume after the leader's session ended still works on the first run's commit (snapshot_for re-exports if removed).
- Side-by-side ordinary checks: each its own thread and its own tab; closing the window drops the receivers (threads end on send failure, as before).
- Fresh-run forget: runs only after the handler; no-op while any tab holds the run.

### Files changed in round 1
crates/vr-ide/src/ai/{mod.rs, team_start.rs, restore.rs, spawn.rs, plugin_src.rs, plugin_fixture.rs, team_native_tests.rs}, crates/vr-ide/src/orch/{mcp.rs, runtime.rs, tools.rs, worker.rs, accounts.rs, stream.rs}, crates/vr-ide/src/orch/testdata/streams/*.jsonl (9), crates/vr-ide/src/ui/tests/orch_agent_tests.rs, crates/vr-ide/src/ai_team_tests.rs, crates/vr-ide/src/remote_ai_tests.rs. plugin_src.rs (P4-1 file): one added read-only method. i18n: no new keys.

### Commands + trimmed output
- New tests: `cargo test -p vr-ide --lib -- each_worker_starts_and_resumes a_start_team_refusal_reason_is_shown_sanitized remote_ai_sessions_get_no_plugin_dir a_new_run_whose_tab_never_starts_leaves_no_record the_start_cleanup_keeps_pinned_snapshots_only` → `test result: ok. 5 passed; 0 failed`; `ordinary_tab_checks_wait_side_by_side…` → `ok. 1 passed`
- Related (same filters as round 0 + `orch_agent_tests`): `test result: ok. 738 passed; 0 failed; 6 ignored; 0 measured; 1626 filtered out; finished in 28.28s` (log r1/related.log)
- rustfmt `--edition 2024` on the 23 changed/new .rs files only (diffs were in ai_team_tests.rs, orch/runtime.rs, orch/tools.rs) → `--check` clean
- Guard (profile line `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`, run exactly; clippy via run-heavy.sh, CARGO_TARGET_DIR=target-p4-2a):
  - `cargo fmt --all --check` → `fmt exit 0`
  - `cargo clippy --workspace --all-targets -- -D warnings` → `Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 2m 34s` / `clippy exit 0`
- `rm -rf target-p4-2a` (that folder only)

### Rule compliance (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the 7 findings; out of scope left: mon_detect/mon_collect `vr-team:` leader-transcript matchers and monitor testdata (P4-2b) |
| BASE-2 | pass | MCP/tool contracts unchanged for callers; `spawn_agent` output keeps its shape (`agent` now `ai-dev-team:<role>` per D124) |
| BASE-3 | pass | each finding's test red by mutation (table above); #5 recorded as unreachable second guard |
| BASE-4 | pass | related + guard output above |
| BASE-5 | pass | all cargo runs via run-heavy.sh |
| BASE-6 | pass | English; why-comments (tools.rs spawn_agent/resume, team_start finish) |
| BASE-9 | pass | #3 sanitize at the display boundary; pins keyed by the authenticated session (`CallCtx.session`), never by request data |
| BASE-10 | pass | related filters only |
| BASE-11 | pass | no stash/checkout/reset; mutations undone by cp |
| BASE-14 | pass | long runs as background tasks, turn ended |
| BASE-15 | pass | nothing stopped |
| BASE-16 | pass | reused `sanitize`, `place::not_available`, `plugin_fixture` (+`pinned`); capabilities.md updated |
| BASE-18 | pass | no agents |
| BASE-19 | pass | progress lines above |
| BASE-20 | pass | removed forgets in start_new/restore.rs replaced by `finish`; `RunId` import removed after grep (restore.rs) |
| BASE-22 | pass | `drop_pin`, `key_of`, `current_commit`, `PLUGIN_NAME` follow neighbours |
| BASE-23 | pass | #5 both entry paths (palette, `/team`); #1 spawn and resume paths |
| BASE-24 | pass | no git index command |
| BASE-25 | pass | guard exactly as written, both parts quoted |
| BASE-32 | pass | D124 applied (task workers `ai-dev-team:`; monitor kept); D118-D120 kept |
| BASE-35 | pass | USER-13 row |
| BASE-38 | pass | rustfmt only on changed files |
| BASE-51 | pass | r1/*.keep copies, cp back, cmp same |
| BASE-54 | pass | builds only in target-p4-2a; removed |
| COST-1, COST-3, COST-4, COST-5, COST-9 | pass | run-heavy; no polling; no full suite; target removed; nothing running |
| COST-8 | pass | Edit tool for code; one-substitution perl/sed on fixtures and single-line mutations |
| COST-10 | pass | related set + orch_agent_tests (names a changed file) |
| COST-13 | pass | logs/copies in qa-artifacts/P4-2a/r1 |
| COST-16, COST-19, COST-20, COST-21 | pass | targeted reads; one related run; only remote test rerun after its own fix |
| USER-13 | pass | code decides which run a worker uses (session key → pin; resume → entry pin), whether a fresh record goes (no tab holds it) |
| AC-T2 | pass | `each_worker_starts_and_resumes_on_its_own_leaders_pinned_run` |
| AC-T3 | pass | current snapshot kept at start (#7 test); side-by-side ordinary checks (#6 test) |
| AC-T11 | pass | `remote_ai_sessions_get_no_plugin_dir` |
| SEC-T7 | pass | `the_start_cleanup_keeps_pinned_snapshots_only` (pins + current kept, others go) |
| SEC-T8 | pass | worker `--plugin-dir` still the snapshot `snapshot_for` just gave (worker argv tests) |

n-a: BASE-7 (no commit) · BASE-8 (no dependency) · BASE-12, BASE-28, BASE-29, BASE-40, BASE-41 (nothing outside the repo) · BASE-13 (only own build folder removed) · BASE-17, BASE-21, BASE-26, BASE-27, BASE-30, BASE-31, BASE-33, BASE-36, BASE-37, BASE-39, BASE-42, BASE-43, BASE-44, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-52, BASE-53 (same reasons as round 0) · BASE-34 (no step blocked) · COST-2, COST-6, COST-7, COST-11, COST-12, COST-14, COST-15, COST-17, COST-18, COST-22 (as round 0; COST-22 covered by BASE-54 row) · AC-T1 (not touched this round) · SEC-T3 (not touched)

Nothing left running.

## Merge fix (round 2)
Task: failures on team/p4-2a after merging master 03061b9 (d8b4700). Worktree .claude/worktrees/p4-2a, target-p4-2a.
Progress:
- read merge logs qa-artifacts/P4-2a/merge/{lib,guard}.log; red evidence for each failure is in those logs (run on d8b4700, unchanged code)
- i18n: removed the 5 dead `team.err_*` keys (en.toml, vi.toml); remote_guard: harness allows a local window's own plugin git in `<state>/team`, plus self-test cases
- started alone.sh (qa-artifacts/P4-2a/merge-fix/alone.sh): each failure alone, S4 tests 3x
- alone.log: i18n green (after fix), ai_away green alone; S4 save tests 4/9 red alone under load avg ~10 on 8 threads (two other heavy jobs)
- coordinator note (a)/(b): added test settings `team.plugin_repo = <tmp>/no-plugin` in Machine::new and test `remote_guard_only_a_local_window_downloads_the_plugin`; red.sh = 2 mutations
- final.sh: lib 2377/0, remote_guard 12/12, S4 tests 9/9 alone at load 2.9, clippy 0; fmt 1 on the new test → rustfmt on that file only
- mutation A (remote check off) stayed green: diag.sh..diag4.sh showed the remote window's download refused by plugin_src ("state folder ... writable by group or others": the test machine made the state dir 0775), so the test could not see it → Machine::new makes the state dir 0700 as vr-ide does; red2.sh + final2.sh started
- red3.log: mutation A now red ("a remote window downloaded: [git ... clone ... <tmp>/no-plugin ...]"), green after cp back
- final2: remote_guard_home_overlap_sweep red (guard-test2-red.log): with a 0700 state dir the window that `remote.disconnect` made local now downloads, creating `<state>/team` in vr-ide's own folder → "team" added to OWN_STATE (vr-ide's own state, like `reload`); final3 started
- two.sh: the two final3 failures pass alone 2x each; whole binary green; whole.sh: whole binary green 2x more (load 3.2 / 1.4)
- target-p4-2a removed (`cargo clean --target-dir`, 6.4 GiB); `qa-artifacts/P4-2a/merge/target` is not mine (pid 748156, another agent's i18n rerun) — left for the leader

### Findings per failure
| # | Failure | Cause | Fix | Red → green |
|---|---|---|---|---|
| 1 | `i18n_tests::every_english_entry_is_used`: `team.err_state_dir/_team_dir/_symlink/_write/_unverified` unused | P4-2a itself (ae3aaa2), not the merge: it removed `team_start::error_text`; team errors now reach the user as `PluginError`'s English text (`PluginError::from(TeamError)`), so no call site names these keys (`git grep` at ae3aaa2: only the .toml files; at 03061b9: team_start.rs:311-315). P4-2a's own runs used related filters only, so the full-lib test first ran in the merge check. Not a race: the test scans sources statically | removed the 5 dead keys from `i18n/en.toml` and `i18n/vi.toml` (no dynamic use: grep for `err_` names and `team.err_{` = none) | red: merge/lib.log:2712; green: alone.log run 1, merge-fix/lib.log (2377 passed, 0 failed) |
| 2 | 3 `remote_file_tests` save tests (S4) | load only: the save must finish inside `place_jobs::JOB_WAIT` (300 ms). P4-2a changes nothing on that path (`git diff 03061b9 ae3aaa2 --stat` has no app.rs / commands/file.rs / place_jobs.rs) | none (S4 code and tests unchanged) | alone at load ~10 on 8 threads: 4 of 9 runs red (alone.log); alone at load 2.9: 9/9 green (final.log); under the full lib: green (merge-fix/lib.log 2377/0). S7 saw the same on master + S7 under load (coordinator) |
| 3 | `remote_guard_session_keeps_the_server_folder_out_of_roots`: "session: started again: started a local program: git ... clone ... https://github.com/mvanvu/ai-dev-team" | P4-2a, not the merge: `team_start::plugin_tick` (P4-2a, approved: prefetch at start and every 10 s) runs in every **local** window; the step "session: started again" is the local window after a restart (it asserts `!app.is_remote()`), the git ran in `<state>/team`. The harness flags every local program but ssh/curl in every step, local windows included. The remote window did not download (its alarm would carry the label "after session: a remote window saved"). No network was reached: the test PATH is the spy (logs, exits 1). P4-2a never ran remote_guard | harness (tests/remote_guard.rs): (a) `Sweep.local` + `own_plugin_git`: git started in `<state>/team` passes only when the step's window is local; a remote window's stays an alarm; (b) test settings `team.plugin_repo = <tmp>/no-plugin` in `Machine::new`, so no test ever names the default repository; (c) state dir 0700 as vr-ide makes it (0775 made plugin_src refuse every download with "state folder ... writable by group or others", which hid a remote window's download from any test); (d) `"team"` in `OWN_STATE` (the window `remote.disconnect` makes local downloads into vr-ide's own state, like `reload`); new test `remote_guard_only_a_local_window_downloads_the_plugin` (AC-T11 on the production build: remote window no git in `<state>/team` within ANSWER, local window yes, from `no-plugin`, never the default repo); self-test rows in `remote_guard_alarms_catch_local_writes_spawns_and_children` (remote git in plugin dir reported, local passes, local git elsewhere reported) | red: merge/guard.log:30; mutation A (remote check of production `plugin_source` removed) red: red3.log "a remote window downloaded: [git ... clone ... <tmp>/no-plugin ...]"; mutation B (no test settings) red: red.log "... https://github.com/mvanvu/ai-dev-team ..."; overlap red without "team": guard-test2-red.log; green: whole binary 3x (two.log, whole.log x2) |
| 4 | `ai_away_tests.rs:729` | known load flake | none | alone: green (alone.log run 1); full lib green (merge-fix/lib.log) |

Production code: unchanged in this round (the remote check in `plugin_source` exists and is now proven by a test on the production build). The coordinator's (a) "a remote window started the clone" is not what the log shows (see #3).

Observed once, not reproduced (final3.log, whole binary right after the 0700 change): `remote_guard_explorer_actions_reach_the_server_only` "Enter on a folder row" listing timeout, and `session_keeps...` "a remote window saved: started a local program:  (in )" — an empty spy line. Both green alone 2x and in 3 later whole runs. Likely cause of the empty line (pre-existing harness race, not fixed: out of scope): the spy appends one line with several `printf` writes, two spies started at once by the in-process helper (terminal + AI session of that step, both on the server) interleave, and the second newline leaves an empty line, read as a local spawn with no folder. Note for the leader: a single-write spy (`printf '%s\t%s%s\n'` built first) would close it.

### Files changed (round 2)
crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/vi.toml (−5 keys each), crates/vr-ide/tests/remote_guard.rs (+130/−12)

### Commands (trimmed)
- `cargo test -p vr-ide --lib` (merge-fix/lib.log): `test result: ok. 2377 passed; 0 failed; 13 ignored; 0 measured; 0 filtered out; finished in 93.03s`
- `cargo test -p vr-ide --test remote_guard` (whole.log run 2): `test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 129.14s`
- `cargo fmt --all --check`: exit 0 (final3.log) · `cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (final3.log)
- `git diff | grep -nE '\|\| true|&& false'`: empty (exit 1)

### Rule compliance (round 2)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the four merge-check failures; S4 code untouched; production code untouched |
| BASE-2 | pass | no contract changed; i18n keys removed had no call site |
| BASE-3 | pass | red evidence per change: merge logs, mutations A/B (red.log, red3.log), guard-test2-red.log |
| BASE-4 | pass | real output quoted above |
| BASE-5 | pass | all cargo runs through run-heavy.sh |
| BASE-6 | pass | English why-comments in remote_guard.rs |
| BASE-9 | pass | no input boundary touched; the test now keeps the network out |
| BASE-10 | pass | lib + remote_guard + guard as the brief lists; no workspace-wide test run |
| BASE-11 | pass | no stash/checkout/reset |
| BASE-14 | pass | every heavy run a background task, turn ended, resumed on notice |
| BASE-15 | pass | stopped nothing; merge/target and pid 748156 left (not mine) |
| BASE-16 | pass | reused Sweep/step_in/alarm/settle/program_name; `local_app` shared by the new test and `alarm_local` |
| BASE-18 | pass | no agents |
| BASE-19 | pass | progress lines above |
| BASE-20 | pass | grep for the 5 keys and `team.err_{` patterns before removal: none |
| BASE-22 | pass | test name `remote_guard_only_a_local_window_downloads_the_plugin` follows the file's prefix |
| BASE-23 | pass | both window kinds covered (remote, local; local made by restart and by disconnect via home sweep) |
| BASE-25 | pass | guard exactly as written: fmt exit 0, clippy exit 0 |
| BASE-35 | pass | USER-13 row |
| BASE-38 | pass | rustfmt on remote_guard.rs only |
| BASE-45 | pass | no test assertion loosened: the session test keeps every assertion; the harness exemption is local-window-only and its scope is itself tested (self-test rows + mutation A red) |
| BASE-51 | pass | mutations from copies in qa-artifacts/P4-2a/merge-fix/*.keep, cp back, `cmp` printed "restored" each time |
| BASE-54 | pass | builds only in target-p4-2a; removed at the end (6.4 GiB) |
| COST-1, COST-3, COST-4, COST-5, COST-9 | pass | run-heavy; no polling; no full workspace suite; target removed; nothing running |
| COST-8 | pass | Edit tool for code; one-line perl mutations in scripts under $TEAM_WS; one guard denial (a read-only `for` loop over git grep) re-run as plain commands |
| COST-10 | pass | i18n change → i18n_tests in the full lib; remote_guard whole binary |
| COST-13 | pass | logs/scripts in qa-artifacts/P4-2a/merge-fix |
| COST-16, COST-19, COST-20, COST-21 | pass | targeted reads; diagnostic runs single-test only |
| COST-22 | pass | one target dir (target-p4-2a), removed |
| USER-13 | pass | code decides: whether a window downloads (production `is_remote` check, proven), which repo a test uses (fixed settings), what the harness tolerates (window kind + folder, decided by code); nothing left to the model |

n-a: BASE-7 (no commit; leader commits) · BASE-8 (no dependency) · BASE-12, BASE-28, BASE-29, BASE-40, BASE-41 (nothing outside the repo) · BASE-13 (only own target removed) · BASE-17 (nothing installed) · BASE-21 (no secrets) · BASE-24 (no git index command) · BASE-26, BASE-27, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-36, BASE-37, BASE-39, BASE-42, BASE-43, BASE-44, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-52, BASE-53 (not exercised in a merge fix) · COST-2, COST-6, COST-7, COST-11, COST-12, COST-14, COST-15, COST-17, COST-18 (as earlier rounds)

Nothing left running.

## Merge fix (round 3)
Task: the 3 minor findings of review_P4-2a_mergefix.md, in crates/vr-ide/tests/remote_guard.rs only. Worktree .claude/worktrees/p4-2a at 538fdc3, target-p4-2a. Logs: qa-artifacts/P4-2a/merge-fix3/.
Progress:
- read review + round 2 notes; copy of the file before: merge-fix3/remote_guard.rs.before
- warm build started (build.sh); fixes 1-3 written with self-test rows and `remote_guard_spy_lines_stay_whole`; rustfmt --check clean
- build.log done (4m09s); green1.log: the 3 touched tests green; red1.log (mutation 1) red + restored; red2.log (mutation 2) red + restored; red3.log (mutation 3) red 2/2 + restored
- gate.sh started (remote_guard x2, lib, fmt+clippy, diff grep) → gate.log
- gate.log: guard1/guard2 13/13 each; lib 2415/1 (ai_away_tests.rs:729, known flake); fmt passed, then run-heavy stopped the script at its 1800 s cap during clippy's first full check build (load avg 59 at start from other worktrees' jobs) → split into guard.sh (flake alone x2, fmt+clippy, diff grep)
- passed so far: remote_guard whole binary 2x (13/13 each), lib 2415/1 with only the known ai_away flake, fmt. The clippy cap at load ~59 came from another task's load loops (now limited, per the leader)
- guard.sh first try: run-heavy waited 1800 s for a slot (both held by S9 jobs) and never ran it (guard-slotwait.log); second try ran to completion (guard.log): flake alone 2/2 green, fmt + clippy exit 0, diff grep empty. No third gate
- target-p4-2a removed (`cargo clean --target-dir`, 6.5 GiB). Nothing running

### Fixes (round 3)
| # | Finding | Fix | Red proof (mutation of the fixed file, restored with cp + cmp) |
|---|---|---|---|
| 1 | the window-is-local check was read once per step and covered every spawn of the step | `Sweep::local` → `local_from: Option<usize>`: `step_in` records the spy-log length (`seen_remote`) after `make`, after `act` when the act began or ended remote, after each SETTLE `pump` while remote, and at the end if still remote; only spy lines at or after that index are exempt, and only when the window ends local. `/proc` children keep the window-is-local-now check (`plugin_child`): git through PATH is the spy and also writes a line. In `..._downloads_the_plugin` the make closure of the local window reads the downloads and the test asserts they were `Some([])` | new self-test row "turned local" (git fetch in the plugin folder from a remote window, then `remote.disconnect`): mutation 1 (index ignored) → red1.log `panicked at remote_guard.rs:1896` (`[] []`, no alarm) |
| 2 | `team` exempt as a top name in both own folders, for every step | `team` removed from `OWN_STATE`; `Sweep::own_team`: new names under `<state>/team` only (not config), and only names first seen while the step's window was local (`team_remote` collects names seen while remote at the same sample points; `team_local` keeps accepted names for later steps) | Home self-test rows: remote window writes `<state>/team/r` → reported; `<config>/team/c.txt` from a **local** window → reported; local window `<state>/team/l.txt` → not reported then or in a later remote step; write then `remote.disconnect` → reported. Mutation 2 (old "team anywhere" rule) → red2.log `panicked at :2052` (= from_remote row, `[]`) |
| 3 | the spy wrote one line through 2+N `printf` writes | the spy builds `l="$(pwd -P)<TAB>${0##*/}"`, appends each arg, then one `printf '%s\n' "$l" >> log` | new test `remote_guard_spy_lines_stay_whole` (32 spies at once, 150 args each, each line must be whole with its own folder); mutation 3 (old spy) → red3.log red 2/2 (`("", " a029 a030 ...")` torn lines). New self-test row: an empty line and a folder-less `git fetch` line are reported from a remote and a local window ("started a local program:  (in )") |

Decision (user away): an act that starts remote and ends local counts all its spawns as remote (fail closed): code cannot tell which part of one `act` call ran before the disconnect. No current test spawns locally inside such an act (both guard runs green).

### Files changed (round 3)
crates/vr-ide/tests/remote_guard.rs (+238/−20). No production code.

### Commands (trimmed)
- remote_guard whole binary, run 1 (guard1.log, load 59): `test result: ok. 13 passed; 0 failed; ... finished in 153.82s`
- remote_guard whole binary, run 2 (guard2.log): `test result: ok. 13 passed; 0 failed; ... finished in 139.31s`
- `cargo test -p vr-ide --lib` (lib.log): `test result: FAILED. 2415 passed; 1 failed` — `ai_away_tests::a_refusal_never_writes_on_and_a_busy_lock_waits_for_a_later_tick` (ai_away_tests.rs:729, `Some((true, 7))` vs `Some((false, 7))`), on the accepted flake list (`ai_away_tests::*`); alone 2/2 `ok. 1 passed` (guard.log); the diff does not touch its module
- `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`: `guard exit 0` (guard.log, clippy.log `Finished`)
- `git diff | grep -nE '\|\| true|&& false'`: empty (`grep exit 1`)

### Rule compliance (round 3)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only remote_guard.rs; the 3 review findings |
| BASE-3 | pass | red1/red2/red3.log, one mutation per fix |
| BASE-4 | pass | real output above |
| BASE-5 | pass | every cargo run through run-heavy.sh |
| BASE-6 | pass | English why-comments only |
| BASE-10 | pass | remote_guard x2, lib once, guard as written |
| BASE-14 | pass | heavy runs in background, turn ended, resumed on notice |
| BASE-15 | pass | stopped nothing of others; slot-holders left alone |
| BASE-16 | pass | reused `rels`, `entry`, `spawned`, `alarm`, `alarm_local`, `local_app`, `step_in` |
| BASE-19 | pass | progress lines above |
| BASE-22 | pass | new test keeps the `remote_guard_` prefix |
| BASE-25 | pass | guard exactly as written, exit 0 |
| BASE-45 | pass | no assertion removed or loosened; exemptions narrowed (per spawn, state folder only, local-created only); new assertions added |
| BASE-51 | pass | remote_guard.rs.keep, cp back, `cmp` printed "restored" after each mutation |
| BASE-54 | pass | builds only in target-p4-2a; removed at the end |
| COST-1, COST-3, COST-9 | pass | run-heavy; no polling; nothing running |
| COST-8 | pass | code and mutations with Edit only; no heredoc/python; no `cd` in my commands outside scripts, no `rm -rf` (a stray empty qa-artifacts folder in the worktree removed with rmdir) |
| COST-13 | pass | logs/scripts in qa-artifacts/P4-2a/merge-fix3 |
| D125 | pass | no account, credential or state store read; one denied `sed` of run-heavy.sh (under the state store) not retried |
| USER-13 | pass | "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user": what the harness exempts is decided by code from the spy-log index sampled at `app.is_remote()`, the program name, the folder and when a name first appeared; nothing left to a model or a person |

n-a: BASE-2 (no contract), BASE-7 (no commit), BASE-8 (no dependency), BASE-9, BASE-21 (no input boundary, no secrets), BASE-17 (nothing installed), BASE-20 (nothing removed), others as round 2.

Nothing left running.
