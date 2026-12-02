# M5b — Monitor MCP tools (report_findings, monitor_status, monitor_ack)

Worktree `.claude/worktrees/m5b`, branch `team/m5b` from master d67abc8.

## Tools available
Agent, Artifact, Bash, Edit, Read, Skill, ToolSearch, Write, SubagentHandback (+ deferred: Monitor, SendMessage, TaskStop, WebFetch, WebSearch, ...).

## Progress
- [start] notes created; reading plan rows, tools.rs, mcp.rs, mon_validate.rs, mon_override.rs, mon_store.rs, mon_model.rs.
- [read done] design: handlers in a child module `orch/tools/monitor.rs` (+ `monitor_tests.rs`), stream::Init gains `plugins`, worker.rs monitor brief names the snapshot.
- [stream/worker edits] `Init.plugins` parsed; `monitor_brief` appends the snapshot sentence; worker test updated.
- [impl] `orch/tools/monitor.rs` (handlers, StageInput, init check, grant views), tools.rs Kind table/dispatch/pin hooks, `orch/tools/monitor_tests.rs` (9 tests). First build + test run in the background (log `qa-artifacts/M5b/test1.log`).

- [run 1] `cargo test -p vr-ide --lib -- orch::tools orch::stream orch::worker::tests::a_monitor_gets` (log `qa-artifacts/M5b/test1.log`): compiles; `test result: FAILED. 50 passed; 1 failed`. The one failure was test data: the proposal fixture's `changes_row.change` held a `\n`, which M4's schema refuses ("changes row field … holds `|` or a newline"). Fixed in `monitor_tests.rs` (newline removed), NOT re-run yet (leader asked for a handover).
- [resume] stray worktree `qa-artifacts/M5b/test1.log` moved with `mv` to `.ai-dev-team/workspace/qa-artifacts/M5b/test1.log`; the emptied worktree `qa-artifacts/M5b` and `qa-artifacts` folders removed with `rmdir` (worktree status shows no qa-artifacts).
- [run 2] same filter (log `test2.log`): `test result: ok. 51 passed; 0 failed` — all 9 `orch::tools::monitor::tests`, the stream tests and `a_monitor_gets_the_exact_argv_settings_env_and_cwd_below_the_shim` green.
- [red proofs] 6 mutations of `monitor.rs`, each FAILED, restored by `cp`, final `cmp` empty (table below).
- [fmt] `cargo fmt --check` flagged layout in the two new files only; the hunks were applied by hand with Edit (copying a rustfmt-formatted scratch copy back was denied; no fmt write ran on the worktree); `fmt --check` then clean.
- [clippy] `--workspace --all-targets -D warnings`: `Finished`, no warning (log `clippy.log`).
- [full lib] first run (log `lib-full.log`): `2804 passed; 1 failed` — `orch::runtime::tests::the_runtime_serves_the_leader_and_worker_tools_over_the_real_bridge` pins the leader's exact tools/list and now also gets `monitor_ack`, `monitor_status` (expected effect of this task). Added both names to the expected list in `crates/vr-ide/src/orch/runtime.rs`; `-- orch::runtime` re-run: `26 passed; 0 failed` (log `runtime.log`).

## HANDOVER (context limit) — resolved: every "Left" item below was done in the resumed run (see Progress, Commands run, Red proofs)

### Done
- `crates/vr-ide/src/orch/tools/monitor.rs` (new, child module of tools.rs): `report_findings` (monitor role; scan id/stage must match the token's role; once per stage via an open-stage slot, released again when the store write fails; findings checked by `mon_validate::check_finding`, merged via `duplicate_of` (run-fix: any open run-fix; rules/note: same scan only), numbered `F-<n>`; proposals parsed, id `P-<n>` set, `validate_proposal` with `default_destination()`, stored `waiting`; scan = findings only, draft = proposals only; reply lists kept + reasons), `monitor_status` (leader only; one checkpoint per call per grant, `checkpoints_open` +1 on each open leader run-fix, `flagged` at `FLAG_AFTER = 2`; run-fixes as `untrusted monitor finding (evidence L<n>): [rule] text | suggested: instruction`, one line, control/bidi dropped; user items never (re-checked with `is_user_item`), only a count; `landed:` notes once per grant (AC-M13 text, D1/D2 wording); overrides from `mon_override::list` not in the grant-start baseline; counts), `monitor_ack` (leader only; done/declined + required reason; user item or unknown → same "no open run-fix" answer), `check_monitor_init` (tools exactly Read, Grep, Glob, `mcp__vr-ide-team__report_findings`; no plugin; no `ai-dev-team:` agent), `ToolEnv::{set_monitor, open_monitor_stage, close_monitor_stage, monitor_init, start_leader_view}`.
- `crates/vr-ide/src/orch/tools.rs`: `mod monitor` + re-exports; `ToolEnv.monitor`; `Kind::{MonitorStatus, MonitorAck}` (names exactly `monitor_status`, `monitor_ack`, leader-only in `allowed`), specs, dispatch; `finding` pattern `F-<n>` in `check_patterns`; `pin_run` → `start_leader_view`, `drop_pin` → `end_leader_view`; leader tools/list test lists the two new tools; module doc.
- `crates/vr-ide/src/orch/tools/monitor_tests.rs` (new, 9 tests listed in the brief).
- `crates/vr-ide/src/orch/stream.rs`: `Init.plugins` (names from `plugins[].name` or strings).
- `crates/vr-ide/src/orch/worker.rs`: `monitor_brief` — the monitor's first message names the snapshot folder (`--add-dir`); monitor argv test updated.

### Left
1. Re-run: `CARGO_PROFILE_DEV_DEBUG=0 <run-heavy.sh> cargo test --manifest-path /home/rainy/DEV/vr-ide/.claude/worktrees/m5b/Cargo.toml -p vr-ide --lib --target-dir /home/rainy/DEV/vr-ide/.claude/worktrees/m5b/target-m5b -- orch::tools orch::stream orch::worker` (expect all green; fix any further test-data issue).
2. Red proofs (logs to `qa-artifacts/M5b/`): copy `monitor.rs` aside, mutate one at a time (e.g. drop the `!r.user_item` check in `leader_run_fix`; `FLAG_AFTER` 2→3; remove `slot.reported = true`; remove the overrides baseline filter; make `check_monitor_init` skip the plugins check; drop `UNTRUSTED` prefix), run the matching test → FAILED, `cp` back, `cmp` empty.
3. DONE gate: `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, full `-p vr-ide --lib`, guards `--test hook_roots --test no_vr_team --test remote_guard`, `|| true`/`&& false` grep on the diff; fill `## Rule compliance`.
4. Check `qa-artifacts/` is gitignored (created `qa-artifacts/M5b/` in the worktree).

### Decisions
- D-M5b-1: keep `--system-prompt` for the monitor (no `--agents`): the code in worker.rs launches without plugin/agent and the init check covers the boundary; nothing in the code shows it cannot work.
- D-M5b-2: the init check refuses ANY loaded plugin (not only `ai-dev-team@…`) and any `ai-dev-team:` agent; the monitor needs none. Real-CLI behaviour unverified.
- D-M5b-3: rules/note findings merge only within their scan (else a recurring gap would never get a draft, since `mon_run` drafts from the scan's own rules findings); run-fixes merge into any open run-fix.
- D-M5b-4: the grant start is `pin_run` (the native leader bind); a grant without one is baselined at its first `monitor_status`. Landed notes go once per grant; overrides added after the start are listed on every call.
- D-M5b-5: `monitor_ack` needs a non-empty reason for both outcomes (done = what was done).
- D-M5b-6: M4 allowlist is already `skills/**`/`agents/**` Markdown (`mon_validate::is_text_target`); no change needed.

### Notes for M6b
- Call `ToolEnv::set_monitor(Arc<Mutex<MonitorStore>>, state_dir)` with the runtime's single Owner store handle (the same one `MonRun::tick` uses).
- On each stage spawn: `open_monitor_stage(scan_id, stage, StageInput{lines, base (D1 base for drafts), identifiers})`; on stage end `close_monitor_stage`; on the init event `monitor_init(...)` and stop the worker on Err.
- Who pins the monitor's run: `WorkerEnv.run` must hold the watched leader's `PinnedRun` before `Worker::spawn_monitor` (it reads `env.run`); the D2 base for the view uses the same pinned commit.
- More exact override baseline: pass the `ForLeader` listing from `ai/mod.rs::leader_overrides` instead of re-listing at `pin_run` (tiny race window today).
- AC-M6 drop counts for the view are in the reply only, not persisted.

### User return items
- Real-CLI QC of SEC-M1 denials (Write/Bash attempt, `~/.claude/.credentials.json` read denied) and of the init event shape (`plugins`, tool names) for the monitor: not done in this run (no real claude).

## Decisions
- D-M5b-1 … D-M5b-6: see HANDOVER → Decisions above (unchanged).
- D-M5b-7 (plugin refusal checked against the row, leader request): "the init check refuses any loaded plugin" cannot break a monitor on a machine where the user has unrelated plugins installed, because the monitor's launch argv already isolates plugins: `monitor_claude_args` (`crates/vr-ide/src/orch/worker.rs`) passes `--setting-sources=` (empty: no user, project or local settings file is read, so the user's `enabledPlugins` never applies), no `--plugin-dir`, no `--agent`, `--strict-mcp-config` and only vr-ide's code-written `--settings`; the argv is pinned exactly by `orch::worker::tests::a_monitor_gets_the_exact_argv_settings_env_and_cwd_below_the_shim` (no `--plugin-dir`/`--agent`). So on a correctly launched monitor `init.plugins` is empty whatever the user has installed. A plugin can show up only if something outside vr-ide's control injects one (e.g. a managed policy that force-enables plugins, or a future claude change that loads installed plugins despite `--setting-sources=`); then refusing is the correct fail-closed answer per SEC-M1 ("never the user's settings, hooks or plugins (USER-4)") — a plugin could carry hooks, skills or MCP servers outside the read-only boundary. The refusal stops that stage with a reason (nothing stored), it does not touch the user's install. Residual: real-CLI QC that the init event of the real monitor launch has `plugins: []` on a machine with plugins installed (user return item).
- D-M5b-7 amended (fix round 2, real-CLI fact from QC): "`init.plugins` is empty on a correctly launched monitor" is FALSE. claude 2.1.334 started with vr-ide's exact monitor argv reports five built-in plugins on every session (`cc-plugin-agents-md`, `-telemetry`, `-privacy`, `-plugin-authoring`, `-verbs`, each `path: "builtin"`, `source: "<name>@builtin"`; capture `qa-artifacts/M5b/qc/real_init_event.json`); no launch flag removes them, so the round-1 rule refused every real monitor stage. New rule (code, `monitor.rs::cli_builtin`): an entry passes only when `name` is non-empty, not `ai-dev-team…`, `path` is exactly `builtin` and `source` is exactly `<name>@builtin`; every other plugin (marketplace or local install: `path` is its folder), an entry missing a field or with a non-string field, a bare string entry, a `plugins` value that is not a list (null included), and entries past the parser's 256-item cap are refused (fail closed). The rest of D-M5b-7 holds: `--setting-sources=` keeps the user's installed plugins out; the exact tool check still bounds what any built-in can add. `Init.plugins` now keeps `{name, path, source}` (`stream::InitPlugin`).
- D-M5b-8: the runtime bridge test pins the leader's exact tools/list; adding `monitor_ack`/`monitor_status` there is the expected effect of this task (`runtime.rs` is outside M8's files).

## Files changed
- `crates/vr-ide/src/orch/tools/monitor.rs` (new)
- `crates/vr-ide/src/orch/tools/monitor_tests.rs` (new)
- `crates/vr-ide/src/orch/tools.rs`
- `crates/vr-ide/src/orch/stream.rs`
- `crates/vr-ide/src/orch/worker.rs`
- `crates/vr-ide/src/orch/runtime.rs` (test only: expected leader tools/list)

## Commands run
All cargo through run-heavy.sh with `CARGO_PROFILE_DEV_DEBUG=0 --manifest-path .claude/worktrees/m5b/Cargo.toml --target-dir .claude/worktrees/m5b/target-m5b`; logs in `.ai-dev-team/workspace/qa-artifacts/M5b/`.
| Command | Log | Result |
|---|---|---|
| `test -p vr-ide --lib -- orch::tools orch::stream orch::worker::tests::a_monitor_gets` | test2.log | `ok. 51 passed; 0 failed` |
| `fmt --all --check` | (stdout) | clean (no output, exit 0) |
| `clippy --workspace --all-targets -- -D warnings` | clippy.log, clippy2.log | `Finished`, no warnings |
| `test -p vr-ide --lib` | lib-full.log | `2804 passed; 1 failed` (runtime tools/list pin, fixed) |
| `test -p vr-ide --lib -- orch::runtime` | runtime.log | `ok. 26 passed; 0 failed` |
| `test -p vr-ide --test hook_roots --test no_vr_team --test remote_guard` | guards.log | `9 passed`, `2 passed`, `15 passed`; 0 failed |
| `grep -nE "\|\| true\|&& false"` on all 6 changed files | — | no hit |

## Red proofs
Copy aside `scratchpad/monitor.rs.orig`; one mutation at a time; `cp` back after each; final `cmp` empty.
| # | Mutation in `monitor.rs` | Test | Log | Result |
|---|---|---|---|---|
| 1 | `leader_run_fix` drops `!r.user_item && !is_user_item` | `the_leader_sees_run_fixes_only_inside_the_untrusted_wrapper_and_never_a_user_item` | red1-user-item.log | FAILED (monitor_tests.rs:397) |
| 2 | `FLAG_AFTER` 2→3 | `a_run_fix_unacknowledged_after_two_checkpoints_is_flagged` | red2-flag-after.log | FAILED (:514) |
| 3 | remove `slot.reported = true` | `the_monitor_reports_once_per_stage_and_code_numbers_routes_and_classes` | red3-once-per-stage.log | FAILED (:177) |
| 4 | overrides baseline filter always true | `only_overrides_and_landings_newer_than_the_grant_start_are_listed` | red4-override-baseline.log | FAILED (:585) |
| 5 | plugins check never fires | `the_init_check_refuses_an_extra_tool_or_a_plugin` | red5-init-plugins.log | FAILED (:707) |
| 6 | drop `{UNTRUSTED}` prefix in `wrapped` | `the_leader_sees_run_fixes_only_inside_the_untrusted_wrapper_and_never_a_user_item` | red6-untrusted-prefix.log | FAILED (:400) |
(Line numbers are from before the hand-applied fmt hunks.)

## Notes for M6b
See HANDOVER → Notes for M6b.

## User return items
- Real-CLI QC of SEC-M1 denials (Write/Bash attempt, `~/.claude/.credentials.json` read denied) and of the init event shape (`plugins: []`, tool names exactly Read/Grep/Glob/report_findings) for the real monitor launch on a machine with unrelated plugins installed (D-M5b-7): not done (no real claude in this run).

## Reuse
| Need | Reused |
|---|---|
| finding/proposal validation | `orch::mon_validate` (`check_finding`, `validate_proposal`, `is_user_item`, `default_destination`) |
| store + atomic writes | `orch::mon_store::MonitorStore` |
| overrides listing | `orch::mon_override::list` |
| display-safe text | `tools::plain` |
| init event parse | `orch::stream::Init` (gained `plugins`) |

## Fix round 1
Brief: reviewer findings 1–5 (run-fix merge routing, order-independent grant baseline, init fails closed, override baseline = the prompt's listing, note on run-fix ↔ run tie). Leader D173: no `--test remote_guard` in the gate; red proofs run the targeted test only. Logs `qa-artifacts/M5b/fix1/`.
- [start] notes section created; read monitor.rs, monitor_tests.rs, tools.rs pin_run, ai/mod.rs start_run, mon_override::for_leader.
- [edits] F1 filter; F2 `GrantView::fill_baseline` (per-part, Option/flag) called from `Desk::view` (pin, status) and from `set_monitor` for every grant; F3 `Slot.init_ok` + `Desk.early_inits`; F4 `ForLeader.kept`, `ToolEnv::pin_run_with_overrides`, `Orchestrator::pin_run_with_overrides`, `start_leader_view(session, Option<OverrideKeys>)`. Tests: helpers `open_stage` (opens + good init), `fixture_without_store`, `landed_before` lifted to fn; 7 new tests. Related run in background (`fix1/test1.log`).
- [run 1] `-- orch::tools::monitor orch::mon_override orch::runtime` (`fix1/test1.log`): `ok. 59 passed; 0 failed`; one `unused_must_use` warning (`early_inits.remove(0)` on a Vec of tuples holding a Result) fixed with `drain(..1)`.
- [red proofs] 7 mutations, each FAILED on its targeted test only (D173), restored by `cp`, both `cmp` empty (table below).
- [fmt] `fmt --check` showed 1 hunk in monitor.rs, 7 in monitor_tests.rs; applied by hand with Edit; re-check clean.
- [handoff, resumed run] tree = 65a5ea2 (WIP on 1704d23), clean status. `qa-artifacts/M5b/` was gone from the main tree's `$TEAM_WS` (the round-1 logs and the QC archive with it; no git copy, `find` over the repo and /tmp/claude-1000 found no `monitor_qc_tests.rs`). New build in `qa-artifacts/M5b/target` (CARGO_PROFILE_DEV_DEBUG=0); logs in `qa-artifacts/M5b/fix1/`.
- [verify] related `-- orch::tools::monitor orch::mon_override orch::runtime` via run-heavy (`fix1/related1.log`): `test result: ok. 59 passed; 0 failed; 0 ignored; 0 measured; 2768 filtered out`, no warning. `rustfmt --check` on the 6 changed files: exit 0. `|| true` / `&& false` grep on the 6 changed files: no hit (grep exit 1).
- [QC adoption] NOT adopted: the source `qa-artifacts/M5b/qc/monitor_qc_tests.rs` no longer exists (see above). Each named QC test maps to a dev test already in `monitor_tests.rs` (table "QC tests" below); the leader decides whether QC re-writes the file.
- [gate] guard, full `--lib`, `--test hook_roots --test no_vr_team` in one background chain via run-heavy (`fix1/guard.log`, `fix1/lib-full.log`, `fix1/guards-tests.log`).

### Per finding
| # | Finding | Fix | Test(s) | Red proof |
|---|---|---|---|---|
| 1 | run-fix merge ignored routing | `store_findings` run-fix candidate filter adds `r.user_item == a.user_item` | `a_leader_run_fix_never_merges_into_an_open_user_item`, `a_user_item_never_merges_into_an_open_leader_run_fix` (also: same routing still merges) | red1-merge-routing.log: filter without the routing check → both FAILED (:892, :907) |
| 2 | grant baseline empty when pin/status came before set_monitor | `GrantView.overrides_at_start: Option<OverrideKeys>` + `landed_baselined`; `fill_baseline` takes only the missing parts; called by `Desk::view` (start_leader_view, monitor_status) and by `set_monitor` for every existing grant; `new_overrides` lists nothing while a grant has no baseline | `a_grant_pinned_before_the_store_came_keeps_its_baseline`, `a_grant_that_asked_for_status_before_the_store_came_keeps_its_baseline` (old override/landing hidden, the ones added after set_monitor listed) | red2-baseline-order.log: no fill in set_monitor → both FAILED (:932, new ones hidden); red2b-empty-baseline.log: the old behaviour (empty baseline when no state) → both FAILED (`left: 2, right: 1`, old shown as new) |
| 3 | init check failed open | `Slot.init_ok` (false until `monitor_init` Ok); report refused "this session's init event was not checked as the monitor's; nothing was stored"; a failed init sticks (`Slot::note_init`); `Desk.early_inits` keeps the result of an init that came before `open_monitor_stage` (bounded MAX_STAGES; a failed one sticks there too; an evicted one leaves the stage refused); re-open keeps the slot's init state; close drops the early entry. Existing tests open stages through `open_stage` (open + good init) | `a_report_before_a_checked_init_is_refused`, `an_init_before_the_stage_opened_counts_and_a_bad_one_sticks` | red3-init-gate.log: gate off → FAILED (:195); red3b-early-init.log: an early failed init forgotten → FAILED (:195) |
| 4 | override baseline re-read at pin | `mon_override::ForLeader.kept` = (n, proposal hash) of the prompt's entries; `ToolEnv::pin_run_with_overrides` / `Orchestrator::pin_run_with_overrides(token, run, Some(kept))` → `start_leader_view(session, Some(keys))` uses them as the baseline (`pin_run` = `…_with_overrides(None)`, re-list as before) | `the_override_baseline_is_the_listing_the_prompt_was_built_from`; `the_snapshot_keeps_only_entries_whose_hash_is_in_the_index_and_reports_the_rest` (asserts `kept`) | red4-prompt-listing.log: prompt keys ignored → FAILED (:968); red5-for-leader-kept.log: `kept` emptied → FAILED (mon_override_tests.rs:439) |
| 5 | run-fixes not tied to their run (design) | no code change (M1 model unchanged); note below | — | — |

**Open on F4 (leader decision):** the call site that holds the `ForLeader` is `ai/mod.rs::start_run` → `pin_workers` → `o.pin_run(token, …)`. `ai/mod.rs` is one of M8's edited files, which this brief forbids touching, so the wiring is NOT made: `start_run` still calls `pin_run` (the old re-list at pin). The wiring is two lines once allowed: pass `overrides.kept` from `start_run` into `pin_workers` and call `o.pin_run_with_overrides(token, PinnedRun{..}, Some(kept.into_iter().collect()))`. Until then behaviour equals 1704d23 for this point (tiny race: an override added by another process between `for_leader` and the pin is never listed to that leader).

### Note for M6b / M9 (finding 5, D172 by the leader)
Open run-fixes carry `scan_id` but no tie to the leader run (grant/pinned run) they were found in. `monitor_status` shows every open leader run-fix to every leader grant, and a new leader run inherits run-fixes found in an earlier run (they keep counting checkpoints and get flagged there). M6b (the runtime that opens stages per watched run) should record which run/grant a scan watched (e.g. the leader key or run commit beside `scan_id` in the store, or a scan → run map), and M9 should let `monitor_status` show and count only the run-fixes of the caller's run, closing (or moving to the Monitor view) those whose run ended. Not changed here: the M1 store model stays as is.

### Round 1 finish (resumed run)
- [qc gap test] the QC list names hostile ANSI/OSC text; the dev tests pinned newline and bidi only. Added `terminal_escapes_in_a_finding_are_stored_as_text_and_never_reach_the_leader` (monitor_tests.rs, end): a leader run-fix whose line, text and instruction hold CSI colour/clear, an OSC title, an OSC 8 link and fake JSON is stored byte for byte, and the `monitor_status` text has no control character and no `\u001b`. First try used `merge_task` in the text: code routed it to the user (effect lexicon), the correct fail-safe answer; the words were changed so the leader path is the one tested. Green alone (`fix1/escapes-green.log`: `1 passed`). `rustfmt` on monitor_tests.rs only.
- [red 8] copy `fix1/monitor.rs.orig`; `wrapped` shows `f.text.clone()` instead of `one_line(&f.text, …)` → `FAILED` at monitor_tests.rs:1103 (`fix1/red8-escapes.log`); `cp` back, `cmp` equal.
- [gate] (first chain stopped with TaskStop before its clippy finished, to add the test above; no process of it left) guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy (`fix1/guard.log`): `Finished`, exit=0, no warning. Full `cargo test -p vr-ide --lib` via run-heavy (`fix1/lib-full.log`): `test result: FAILED. 2804 passed; 9 failed; 15 ignored` — every orch test passes (monitor, mon_override, runtime included); the 9 failures are outside the diff (below). `--test hook_roots --test no_vr_team` via run-heavy (`fix1/guards-tests.log`): `ok. 9 passed`, `ok. 2 passed`, exit=0.
- [rerun once] the 9 failures in one filtered run (`fix1/rerun-not-mine.log`): docker pipe test `ok` (load flake); 8 still fail. None of them is in a module the diff touches (`git diff --stat 1704d23..HEAD`: only `orch/mon_override*.rs`, `orch/runtime.rs`, `orch/tools.rs`, `orch/tools/monitor*.rs`).

### known-red (leader: fail the same on master 26aa7fa, owned by row FL11; not investigated)
All 8 failures that still failed on the rerun are on the leader's known-red list: `remote_ai_tests::*` (host codex on PATH), `remote_file_tests::remote_file_link_prompt_in_vietnamese_at_80x24`, `cleanup::tests::procscan_sees_a_process_whose_cwd_is_under_a_folder` (foreign vr-telex process), `recovery::tests::deferred_panics_are_bounded_and_the_rest_counted` (flaky). Gate result without them: every other test of the full `--lib` passes (2804 passed).

### not mine (full --lib, rerun once, still failing; first lines, = the known-red list above)
- `remote_ai_tests::{installs::remote_flow_never_touches_the_fake_accounts_install_files, qc_s8a::remote_ai_qc_s8a_places_flow, remote_ai_drop_then_enter_restarts_with_the_continue_arguments, remote_ai_server_session_reads_no_local_account_state, remote_ai_starts_in_session_place}` — remote_ai_tests.rs:615 `left: Some("/usr/bin/codex") right: None` (the host has a real codex on PATH).
- `cleanup::tests::procscan_sees_a_process_whose_cwd_is_under_a_folder` — cleanup/tests.rs:330 `every process of ours was read: ["7782 vr-telex (non-dumpable): a program under $HOME"]` (a host process).
- `recovery::tests::deferred_panics_are_bounded_and_the_rest_counted` — recovery.rs:645 `Some("and 7 more worker panics")` (counts panics of tests running in parallel).
- `remote_file_tests::remote_file_link_prompt_in_vietnamese_at_80x24` — `snapshot assertion for 'remote_file_link_prompt_vi_80x24' failed in line 1267`.
- flaky under load (passed on rerun): `cleanup::cat::docker::tests::a_process_left_holding_the_output_pipe_does_not_hold_the_scan`.
- the failing snapshot test wrote `crates/vr-ide/src/snapshots/vr_ide__remote_file_tests__remote_file_link_prompt_vi_80x24.snap.new` in the worktree during my runs; removed with `rm` (created in this run). `git status --short` after: only ` M crates/vr-ide/src/orch/tools/monitor_tests.rs` (the new test; the rest of round 1 is in 65a5ea2).

### BLOCKED-STEP
- QC adoption skipped (leader: qa-artifacts/ is git-ignored and did not travel from the old machine; the M5b re-check qc writes the tests again) — the source `qa-artifacts/M5b/qc/monitor_qc_tests.rs` does not exist any more (the whole `qa-artifacts/M5b/` folder was gone from the main tree's `$TEAM_WS` when this run started; no git copy). Not reconstructed under QC's name; mapping below, one gap closed by the test above.

### QC tests (05_qc_report.md M5b) → tests in the tree
| QC test | Covered by (monitor_tests.rs) |
|---|---|
| `qc_worker_and_leader_calling_report_findings_are_refused` | `workers_and_the_monitor_never_reach_status_or_ack_and_the_leader_never_reports` (Leader and worker on ReportFindings: "not available"; handler refuses Leader too) |
| `qc_second_report_same_stage_refused_new_stage_accepted` | `the_monitor_reports_once_per_stage_and_code_numbers_routes_and_classes` ("already reported", then the draft stage of the same scan accepted) |
| `qc_hostile_text_is_stored_as_text_and_shown_as_one_line_data` | `the_leader_sees_run_fixes_only_inside_the_untrusted_wrapper_and_never_a_user_item` (instruction to the leader, fake JSON, newline, bidi) + new `terminal_escapes_in_a_finding_are_stored_as_text_and_never_reach_the_leader` (ANSI, OSC) |
| `qc_status_never_has_user_items_and_wraps_every_run_fix` | `the_leader_sees_run_fixes_only_inside_the_untrusted_wrapper_and_never_a_user_item` |
| `qc_ack_needs_a_reason_for_done_and_declined` | `the_leader_acks_done_or_declined_once` |
| `qc_flag_after_two_checkpoints_not_one` | `a_run_fix_unacknowledged_after_two_checkpoints_is_flagged` |
| `qc_overrides_older_than_grant_start_not_listed` | `only_overrides_and_landings_newer_than_the_grant_start_are_listed`, `the_override_baseline_is_the_listing_the_prompt_was_built_from`, the two `…before_the_store_came_keeps_its_baseline` tests |
| `qc_init_check_refuses_extra_tool_missing_report_any_plugin_and_team_agent` | `the_init_check_refuses_an_extra_tool_or_a_plugin` (extra tool, missing report_findings, plugin object and string, `ai-dev-team:` agent, duplicate) |

### Per finding (reply)
| # | Reply | Where |
|---|---|---|
| 1 run-fix merge ignored routing | fixed | monitor.rs `store_findings` (`r.user_item == a.user_item`); 2 tests; red1 |
| 2 grant baseline order | fixed | monitor.rs `GrantView::fill_baseline`, `Desk::view`, `set_monitor`; 2 tests; red2, red2b |
| 3 init fails open | fixed | monitor.rs `Slot.init_ok`, `Slot::note_init`, `Desk.early_inits`; 2 tests; red3, red3b |
| 4 override baseline re-read at pin | fixed in vr-ide tools/runtime/mon_override; the two-line call-site wiring in `ai/mod.rs::start_run` is held for the leader's step after M8 merges (brief) | `ForLeader.kept`, `pin_run_with_overrides` (ToolEnv, Orchestrator); 1 test + 1 assert; red4, red5 |
| 5 run-fixes not tied to run | no code change (D172: M6b/M9) | note above |
Red-proof logs red1–red5 of the earlier part of this round were in the lost `qa-artifacts/M5b/fix1/`; the related run now (59 passed) and red 8 were run on this tree; red1–5 not re-run (D173 cost rules, brief: verify by build + targeted run).

### New states (round 1)
| State | quit / end | error halfway | input changes / second request | concurrent writer | call never returns |
|---|---|---|---|---|---|
| `Slot.init_ok` / `refused` | `close_monitor_stage` drops the slot | an Err init sticks (`note_init`), report refused, nothing stored | re-open keeps the init result; a later good init never clears a failed one (`an_init_before_the_stage_opened_counts_and_a_bad_one_sticks`) | all under the desk mutex | no I/O in the check |
| `Desk.early_inits` | close drops the entry | a failed early init sticks when the stage opens (same test) | bounded to MAX_STAGES; an evicted init leaves its stage refused (fail closed) | desk mutex | no I/O |
| `GrantView.overrides_at_start: Option` / `landed_baselined` | `end_leader_view` drops the grant | listing unreadable → stays None, nothing listed as new, retried on the next view | filled once per part, call order free (`a_grant_pinned_before_the_store_came…`, `a_grant_that_asked_for_status_before…`) | store handle read under its own mutex, no file lock on the caller thread | `mon_override::list` reads the state dir (local, 0700) |

### Readers (BASE-47: the grant baseline is computed differently)
`new_overrides` (overrides listed by `monitor_status`) and the landed-note filter in `monitor_status` read `GrantView`; `start_leader_view` and `monitor_status` fill it through `Desk::view`; `set_monitor` fills existing grants. `ForLeader.kept` readers: `ToolEnv/Orchestrator::pin_run_with_overrides` (caller in ai/mod.rs pending, see F4). `ai/mod.rs` builds `ForLeader::default()` in two places: compiles unchanged (Default derived).

### Self-review (COST-31, code-review-checklist over 1704d23..HEAD)
- Correctness: `monitor_init` with an opened slot returns after `note_init`; without one it merges with an earlier early entry (Err wins). `start_leader_view` replaces the grant (checkpoints reset, as before) and keeps a given prompt baseline. `new_overrides` lists nothing without a baseline (prompt never repeated). Removed `baseline()` had no other caller (`grep -rn 'baseline(&'`: only the unrelated `cleanup::throttle::baseline`).
- Security: report still refused before an Ok init (fail closed); routing check keeps a leader run-fix from hiding inside a user item and the reverse; output still through `one_line`/`plain` (new ANSI/OSC test, red 8).
- Tests: 8 new tests in this round, 8 red proofs; no `|| true` / `&& false`.
- Out of scope: F4 call site (ai/mod.rs, M8's file) and F5 (M6b/M9).

## Fix round 2
Brief: QC real-CLI finding 1 (built-in plugins refused), reviewer m2 (re-open keeps init_ok), m3 (merge filter vs leader predicate). Logs `qa-artifacts/M5b/fix2/`. Task base cdfac3c.
- [resume] the previous agent's process ended mid-round; on disk: edits to `orch/stream.rs`, `orch/tools/monitor.rs`, `orch/tools/monitor_tests.rs` on top of cdfac3c, plus `fix2/red-before.log` (4 new tests FAILED on cdfac3c code), `fix2/related.log` (`92 passed`), reds red1/red2 done. Its red3 mutation was still applied to `monitor.rs` (`diff fix2/monitor.rs.fixed monitor.rs` showed the `!p.name.starts_with("ai-dev-team")` line missing): restored with `cp fix2/monitor.rs.fixed`, `cmp` equal. Code for all three findings judged complete on review of the diff; left: reds 3–5, related run, guard, guards tests, notes.
- [reds part 2] `fix2/reds2.sh` (red3 team name, red4 plugins not a list, red5 item-cap overflow): all three FAILED on the targeted test, `cmp: both restored` (`fix2/reds2.out`).
- [gate] related set, guard, `--test hook_roots --test no_vr_team` via run-heavy in one background chain (`fix2/related2.log`, `fix2/guard.log`, `fix2/guards-tests.log`): all exit 0 (output below). Full `--lib` not run (brief: the merge check runs it).

### Per finding (round 2)
| # | Finding | Reply | Fix | Test(s) | Red |
|---|---|---|---|---|---|
| 1 | MAJOR: real init lists 5 built-in `cc-plugin-*` plugins; any non-empty `plugins` refused every real monitor stage | fixed | `stream.rs`: `Init.plugins: Vec<InitPlugin {name, path, source}>`; `plugins()` keeps objects field by field, a bare string = name only, a non-list (null too) = one unknown entry, entries past `MAX_ITEMS` = one extra unknown entry (fail closed). `monitor.rs::check_monitor_init` refuses every entry that is not `cli_builtin` (non-empty name, not `ai-dev-team…`, `path == "builtin"`, `source == "<name>@builtin"`) and names only the foreign ones | QC test adopted verbatim: `qc_the_real_monitor_init_event_passes_the_init_check` (real 2.1.334 event); negatives: `the_init_check_refuses_every_plugin_the_cli_does_not_ship_built_in` (marketplace install, builtin path + other source, builtin source + real path, source of another name, no path/no source/neither, non-string path, no name, bare string, team plugin dressed as built-in, plugins not a list, plugins null, plugin past the 256-item cap; built-ins only and no field pass); old `the_init_check_refuses_an_extra_tool_or_a_plugin` still green | red-before (cdfac3c code): QC test FAILED `left: Err("the monitor session loaded plugins: cc-plugin-agents-md, …")`; red1 path check dropped, red2 source check dropped, red3 team-name check dropped, red4 non-list → empty, red5 overflow entry dropped: each FAILED (`fix2/reds.out`, `fix2/reds2.out`) |
| 2 | m2: re-open kept `init_ok` | fixed | `open_monitor_stage`: a re-opened slot takes only `refused` from the old one; `init_ok` starts false, so the new session needs its own checked init (an early init of the new session still counts through `early_inits`) | `a_stage_opened_again_needs_its_new_session_init_checked` (re-open → report refused "init event was not checked", nothing stored; good init → accepted); sticky refusal across re-open still pinned by `an_init_before_the_stage_opened_counts_and_a_bad_one_sticks` | red-before: FAILED at monitor_tests.rs:194 (report accepted without a fresh init) |
| 3 | m3: run-fix merge filter compared the stored `user_item` flag | fixed | `to_leader(f, user_item)` = `!user_item && !is_user_item(f)`; `leader_run_fix` and the `store_findings` run-fix merge filter both use it | `a_leader_run_fix_never_merges_into_one_the_leader_cannot_see` (an open run-fix whose stored flag says leader but whose effect makes it a user item: hidden from the leader, and a new leader run-fix is kept as F-2 to the leader, not merged into it) | red-before: FAILED at monitor_tests.rs:1259 (`merged_into: F-1`) |

### Trimmed output (round 2)
```
related (orch::tools::monitor orch::mon_override orch::runtime orch::stream): test result: ok. 73 passed; 0 failed; 0 ignored; 0 measured; 2759 filtered out
guard (cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings): Finished `dev` profile [unoptimized] target(s) in 2m 32s, exit=0
--test hook_roots: ok. 9 passed; 0 failed   --test no_vr_team: ok. 2 passed; 0 failed
reds2.out: red3-team-name FAILED · red4-not-a-list FAILED · red5-overflow FAILED · cmp: both restored
|| true / && false in the diff: no hit
```

### New states (round 2)
| State | quit / end | error halfway | input changes / second request | concurrent writer | call never returns |
|---|---|---|---|---|---|
| `InitPlugin {path, source}` | parsed per event, no state kept | a malformed field becomes `None` → refused | a new init re-parses; a re-opened stage needs its own (finding 2) | none (pure parse) | no I/O |
| re-open resets `init_ok` | close drops the slot | a bad new init sticks (`note_init`) | refusal of the old session stays sticky (existing test) | desk mutex | no I/O |

### Self-review (round 2)
- `cli_builtin` is the only allow path; every unknown shape maps to an entry with `path: None` so it can never match. Built-in tools are still bounded by the exact tool check above it (the real event shows only the four tools).
- No other reader of `Init.plugins` (`grep -rn '\.plugins\b\|InitPlugin' crates/vr-ide/src`: only monitor.rs and monitor_tests.rs).
- Files: only `orch/stream.rs`, `orch/tools/monitor.rs`, `orch/tools/monitor_tests.rs`; `ai/mod.rs` untouched.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | round 2: `git diff --stat` = orch/stream.rs, orch/tools/monitor.rs, orch/tools/monitor_tests.rs only; ai/mod.rs untouched. `git diff --stat 1704d23..HEAD` + worktree: only orch/mon_override.rs, mon_override_tests.rs, runtime.rs, tools.rs, tools/monitor.rs, tools/monitor_tests.rs; ai/mod.rs untouched (brief) |
| BASE-2 | pass | tool names/arguments/replies of report_findings, monitor_status, monitor_ack unchanged; additions are new pub fns beside `pin_run` (`pin_run` keeps its signature) |
| BASE-3 | pass | round 2: `fix2/red-before.log` (4 new tests FAILED on cdfac3c code) + red1–red5 (`fix2/reds.out`, `fix2/reds2.out`) FAILED. each fix has a test seen failing by mutation: red1–red5 (Per finding table), red 8 `fix1/red8-escapes.log` FAILED at monitor_tests.rs:1103 |
| BASE-4 | pass | round 2: related `73 passed; 0 failed`, guard exit=0, hook_roots `9 passed`, no_vr_team `2 passed` (`fix2/*.log`). trimmed output above: related `59 passed`, guard exit=0, full lib `2804 passed; 9 failed` (not mine), guards `9 passed`/`2 passed` |
| BASE-5 | pass | guard, full lib, guards and related set through run-heavy.sh; nothing left running |
| BASE-6 | pass | comments in English explain why (e.g. monitor.rs `fill_baseline`, `monitor_init`), no bug history |
| BASE-9 | pass | report refused until init Ok (`a_report_before_a_checked_init_is_refused`); role checks unchanged (`workers_and_the_monitor_never_reach_status_or_ack…`); escapes stripped (red 8) |
| BASE-10 | pass | related set + the gate the brief names; failures outside the diff rerun once and listed under "not mine" |
| BASE-11 | pass | no stash/checkout/restore/reset/branch switch; edits by Edit/perl/rustfmt on task files only |
| BASE-14 | pass | gate and builds run as background tasks (blt9zldpg, bfgd2r0m9); turn ended, resumed on notification |
| BASE-15 | pass | TaskStop bn94dhohg (own chain); no pkill/killall |
| BASE-16 | pass | Reuse table above; round reuses `mon_override::list`, `ForLeader`, `one_line`/`plain`; nothing new for capabilities.md |
| BASE-17 | pass | no SDK/tool installed; nothing written to $TEAM_TOOLS |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | progress lines under "Fix round 1" and "Round 1 finish" |
| BASE-20 | pass | removed `baseline()`: `grep -rn 'baseline(&'` finds only cleanup::throttle (unrelated) |
| BASE-22 | pass | `pin_run_with_overrides`, `OverrideKeys`, `kept` follow `pin_run`, `ForLeader` field naming |
| BASE-23 | pass | baseline paths: pin then status, status before store, pin before store, prompt listing (4 tests); init before and after stage open (2 tests) |
| BASE-24 | pass | no git add/commit/stash by me; leader commits |
| BASE-25 | pass | round 2 `fix2/guard.log` exit=0 (exact guard). profile guard exactly `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` (`fix1/guard.log` exit=0) |
| BASE-32 | pass | D172: no store-model change (note for M6b/M9); D173: no remote_guard, red proofs targeted, full lib once; D174/D174-amended: AW-2 row, nothing here contradicts it |
| BASE-34 | pass | round 2: no denial; QC test adopted verbatim. BLOCKED-STEP recorded: QC adoption (source file missing) |
| BASE-35 | pass | USER rows below |
| BASE-38 | pass | `rustfmt --edition 2024` on crates/vr-ide/src/orch/tools/monitor_tests.rs only |
| BASE-46 | pass | round 2: gate chain ran after the last code change (restore of monitor.rs from `fix2/monitor.rs.fixed`). guard/full lib/guards ran after the last code change (the escape test) |
| BASE-47 | pass | `### Readers` above |
| BASE-51 | pass | round 2: reds from `fix2/{monitor,stream}.rs.fixed`, `cp` back, `cmp: both restored`; the mutation the ended process left on monitor.rs was undone by `cp`, `cmp` equal. red 8 from `fix1/monitor.rs.orig`, `cp` back, `cmp` equal |
| BASE-54 | pass | round 2 logs in `qa-artifacts/M5b/fix2/`, target `qa-artifacts/M5b/target`. build in `$TEAM_WS/qa-artifacts/M5b/target` (CARGO_PROFILE_DEV_DEBUG=0), logs in `qa-artifacts/M5b/fix1/` |
| COST-1 | pass | heavy runs via run-heavy.sh; single-test runs direct |
| COST-2 | pass | developer tests only |
| COST-3 | pass | no sleep/pgrep waits; one `ps` check after TaskStop |
| COST-4 | pass | full `--lib` once in the gate (brief) |
| COST-5 | pass | no browser/server/watcher started |
| COST-8 | pass | batched reads; one append for the new test |
| COST-9 | pass | round 2: both background tasks (byj0cq96l, bqzgu4617) completed; nothing left running. nothing left running (both background tasks finished or stopped) |
| COST-10 | pass | related set `orch::tools::monitor orch::mon_override orch::runtime` = tests of the changed files (callers grep: only runtime.rs, tools.rs, monitor_tests.rs) |
| COST-13 | pass | only logs and the mutation copy in `qa-artifacts/M5b/fix1/` |
| COST-16 | pass | full output in logs; only grep summaries read |
| COST-26 | pass | related set + red proof on the targeted test only |
| COST-28 | pass | docker pipe test failed once, passed on rerun, module not in the diff: listed as flaky |
| COST-31 | pass | `### Self-review` above |
| AC-M6 | pass | round 2: merge filter and leader view share `to_leader` (`a_leader_run_fix_never_merges_into_one_the_leader_cannot_see`). run-fix merge respects routing (F1 tests); wrapper and one-line text incl. ANSI/OSC (new test); ack/flag tests green in related1.log |
| AC-M12 | pass | baseline = prompt listing / order-independent (`the_override_baseline_is_the_listing_the_prompt_was_built_from`, two `…before_the_store_came…` tests) |
| AC-M13 | pass | landed notes once per grant, baseline also when the store came late (`a_grant_pinned_before_the_store_came_keeps_its_baseline`) |
| SEC-M3 | pass | round 2: a re-opened stage needs a fresh checked init (`a_stage_opened_again_needs_its_new_session_init_checked`). report only after a checked init (`a_report_before_a_checked_init_is_refused`, red3/red3b); once per stage unchanged |
| SEC-M1 | pass | round 2: only CLI built-ins (`path == builtin`, `source == <name>@builtin`) pass the init check; any other plugin, missing field or unknown shape refused (`the_init_check_refuses_every_plugin_the_cli_does_not_ship_built_in`, red1–red5); real 2.1.334 init accepted (`qc_the_real_monitor_init_event_passes_the_init_check`) |
| SEC-M8 | pass | leader run-fix never merged into a user item (F1); escapes and bidi never reach the leader (red 8, red6 earlier) |
| SEC-M13 | pass | hostile escape text stored as text byte for byte (new test asserts stored == input) |
| USER-4 "vr-ide stays self-contained — never change other applications or system settings" | pass | no settings or other app touched; plugin refusal stops the stage only (D-M5b-7) |
| USER-11 "while away no step may stop on a permission prompt" | pass | no call in this run asked for permission |
| USER-12 "while away the leader asks nothing and proposes nothing that waits on the user" | pass | nothing asked; QC gap decided and recorded (BLOCKED-STEP + mapping) |
| USER-13 "vr-ide code is the primary decision maker" | pass | code gates the report on the init check, routes merges, picks the baseline; the model only reports |
| USER-16 "parallel + CARGO_PROFILE_DEV_DEBUG=0 in their own target" | pass | `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/M5b/target CARGO_PROFILE_DEV_DEBUG=0` on every cargo run |
| USER-17 "a denied tool call = drop that call, record one line, continue" | pass | no call denied in this run; would be recorded here |
| USER-18 "anything to remember is written under .ai-dev-team, never the Claude memory folder" | pass | notes only in $TEAM_WS/04_dev_M5b.md |
n-a: BASE-7 (no commit by me) · BASE-8 (no dependency change) · BASE-12, BASE-40 (nothing written outside this repo) · BASE-13 (no untracked file deleted) · BASE-21, BASE-41 (no secret or credential handled) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data written) · BASE-28 (no third-party code) · BASE-29 (no browser) · BASE-31 (no container) · BASE-33 (no outside system state) · BASE-36 (single app crate, no scope change) · BASE-37 (review findings, not a runtime defect on the app) · BASE-39 (no schema change; the monitor store model unchanged) · BASE-42 (no test settings change) · BASE-43 (no access rule change) · BASE-44 (no fake data adapter flow) · BASE-45 (no AC added) · BASE-48 (no machine state reported) · BASE-49 (no program usage probed) · BASE-50 (developer, not a verifier) · BASE-52 (no request closed) · BASE-53 (no stored outside value with a reset) · BASE-55 (no screen)
n-a: COST-6, COST-7, COST-11, COST-15, COST-17, COST-19, COST-20 (no screens, browser, e2e or goldens) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34 (leader rules) · COST-14 (no CI or deploy wait) · COST-18 (full run not doomed by environment) · COST-21, COST-24 (qc rules) · COST-23 (no run over 30 min) · COST-25 (no load generator) · COST-30 (reviewer rule) · COST-35 (no COST-35 text in the 1.0.50 references; nothing to apply)
n-a: USER-1, USER-5, USER-6 (keys / proposals, no UI) · USER-2, USER-3 (no mockup or UI) · USER-7 (no account switch path) · USER-8, USER-14 (disk cleanup features, not this row; own target kept in qa-artifacts/M5b/target for the F4 follow-up, the leader removes it) · USER-9, USER-10, USER-15 (leader status messages) · USER-19 (AW-2 row, D174)

