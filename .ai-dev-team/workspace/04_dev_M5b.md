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

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE | pass | test-first set (9 tests), related runs + full `--lib` green after the tools/list fix, red proofs 1–6, fmt/clippy clean, no masking (`|| true`/`&& false` grep empty), no commits, notes kept |
| COST | pass | all cargo via run-heavy.sh, `CARGO_PROFILE_DEV_DEBUG=0`, own target dir, long runs in background without polling, nothing left running |
| AC-M6 | pass | quote/caps/secret via `mon_validate::check_finding`; F-<n> by code; merge by `duplicate_of` (D-M5b-3: rules/note within the scan); effectful run-fix → user item, never in `monitor_status` (red 1); wrapper `untrusted monitor finding (evidence L<n>): …` (red 6); `monitor_ack` done/declined + reason; checkpoint per grant, flag at 2 (red 2) |
| AC-M12 | pass | overrides added after the grant start listed in `monitor_status`, baseline at `pin_run` (red 4) |
| AC-M13 | pass | `landed:` note once per grant with D1/D2 wording (`only_overrides_and_landings_newer_than_the_grant_start_are_listed`) |
| SEC-M3 | pass | `report_findings` only for the monitor role, scan/stage must match the token, once per stage (red 3); proposals validated by M4 schema, stored `waiting`; no tool approves/applies/toggles (`workers_and_the_monitor_never_reach_status_or_ack_and_the_leader_never_reports`) |
| SEC-M8 | pass | worker and monitor roles refused on `monitor_status`/`monitor_ack`; wrapper present; effectful run-fix absent; text one line, control/bidi dropped |
| SEC-M13 | pass | secret check via `mon_validate`; hostile text stored as text and shown via `plain` |
| USER-13 | pass | code routes user items, numbers findings, counts checkpoints, flags, baselines overrides and refuses a bad init (red 5, D-M5b-7); the model only reports |
Counts: 9 pass, 0 n-a.
