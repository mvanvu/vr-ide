# Review P4-2a — launch wiring, run pinning, workers on the pinned commit

Verdict: **CHANGES_REQUESTED** (2 major, 1 medium security, 4 minor)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.
Scope: worktree `/home/rainy/DEV/vr-ide/.claude/worktrees/p4-2a` (base b03e5dc), `git diff` + 2 untracked files. Notes: `$TEAM_WS/04_dev_P4-2a.md`, both sections.

## Findings

[major] crates/vr-ide/src/ai/mod.rs:1225, orch/runtime.rs:363, orch/tools.rs:2475 / 2696 — AC-T2: the worker pin is per orchestrator (per repo), not per run
Scenario: team tab A in repo R starts run RA (commit C1). A pull brings C2, and the user starts a second team tab B in R (run RB, C2). B's leader binds, so `pin_workers` replaces the one `WorkerEnv.run` with C2. A's leader then calls spawn_agent and its worker gets C2. An account switch of A re-pins C1, and B's workers flip back. `ToolEnv::resume_agent` (tools.rs:2696, an account-limit resume) also resumes a worker of either run on whatever was pinned last. Nobody is told. This breaks "a running team run keeps its pinned snapshot for every new worker", and the notes record it as a known gap ("last bound leader wins").
Fix: key the pin by the leader's grant token. The MCP server knows which leader token calls spawn_agent, so keep a `token → PinnedRun` map that `bind` sets and `retire` clears. Store the `PinnedRun` (or its commit) in the agent entry at first spawn and use that entry's commit in `resume_agent`. Add a test with two leaders on different commits.

[major] crates/vr-ide/src/ai/spawn.rs:105 vs orch/worker.rs:121/476, orch/accounts.rs:1710 — integration gap: the snapshot plugin and the agent prefix do not match until P4-2b
Scenario: the code is merged to master as it is. Leaders now run `/ai-dev-team:dev-team` from the snapshot, and task workers get `--plugin-dir <ai-dev-team snapshot>` with `--agent vr-team:<role>`. The declared-agent check (worker.rs:1393) passes because it reads `agents/<role>.md`, but claude cannot resolve `vr-team:developer` in a plugin named `ai-dev-team`. Every native worker then runs without its role prompt or rules, and nothing reports it. The stream tracker (`accounts.rs:1710`) and the `mon_detect` matchers are also still on `vr-team:`. The plan gives the prefix to P4-2b, so this is about merge order, not wrong code in this diff.
Fix (pick one): the leader merges P4-2a only together with P4-2b, so master never builds the mixed state. Or this task moves the `team::PLUGIN` prefix of task-worker `--agent` to `ai-dev-team` (a one-line change plus `agent_id` tests) and leaves the rest to P4-2b.

[medium] crates/vr-ide/src/ai/team_start.rs:621-627 (→ `app.error(e)` in start_new, restart_checked, switch, restore) — CWE-150: plugin errors reach a notice without the SEC-15 display filter
Data path: `PluginError` text (git or fetch messages, paths from the fetched tree, e.g. the symlink refusal) and the `NoPlugin { reason }` of `wait_first` (`last_error` of a network fetch) → `Failed.text` → `app.error` → status bar (status_bar.rs renders `n.text` as it is).
Exploit: the network repo (or a MITM on a non-pinned remote) puts a file path with ESC, BIDI or C1 characters in a commit. The export refuses it, and the refusal text with those characters reaches the user's notice row. The old `error_text` sanitized every detail, and `show()` sanitizes the notes but not `f.text`.
Fix: `sanitize(&f.text)` in `finish`, plus a test with a control character in a refusal reason.

[minor] crates/vr-ide/src/ai/restore.rs:433, mod.rs `restart_checked`, team_start.rs:381 — run records of runs that never started leak
Scenario: a saved team tab whose record is missing gets a fresh run R2 (`Ok(None)` → `new_run`). If the reopen then fails, the filter `RunId::new(&job.saved.run).is_none()` sees a valid saved id and never forgets R2. A tab closed while its `NewRun` check waits (`restart_checked`/`ensured` return early) also leaves its new record. Each leaked record keeps a snapshot (and its released tips) forever.
Fix: forget `ready.run` whenever it differs from `RunId::new(&saved.run)` (restore) or from the tab's `s.run` before the check. Handle the "tab gone" early returns the same way.

[minor] crates/vr-ide/src/ai/team_start.rs:448-455 — wrong notice for Start Team in an SSH window
Scenario: Start Team in a remote window. `check` finds no plugin source and says "ai-dev-team is not available here (settings team.plugin_repo, team.plugin_branch)", untranslated. Before this change the user got the translated `place::not_available("The AI team")`. The new text sends the user to settings that are fine.
Fix: in `check` (or `launch`), when `app.is_remote()`, return `place::not_available(lang, "The AI team")` first.

[minor] crates/vr-ide/src/ai/mod.rs:879 — a second `/ai claude` or picker Enter is dropped without a word
Scenario: the first clone is running (up to 20 s, AC-T3) and the user opens a second claude tab. `open_new` returns `Ok(())` and nothing happens, with no notice. An ordinary tab waiting also makes Start Team say `team.already` ("team is already starting"), which is wrong.
Fix: let ordinary checks wait side by side (they are independent), or at least give an info notice. Make `starting_new` for team look only at `Then::New { team: true }`.

[minor] crates/vr-ide/src/ai/team_start.rs:349-361 — SEC-T7 "not the current" is not kept
Scenario: the start cleanup keeps only the records' pins and running dirs, so when no session is running it deletes the current branch tip's snapshot. The next claude tab then exports and hashes the whole tree again on its check (a slower first start every launch, against "starts at once" in AC-T3).
Fix: add the branch's current commit to `keep` (read it in the same `plugin-start` thread before `cleanup_at_start`).

Deviations judged:
- Prefetch offered every 10 s: accepted. `kick_if_due` is a mutex plus a clock check, so it still fetches at most once per 5 min, and the UI thread never blocks.
- `session.rs` `run` field: accepted. It holds an id only; `sanitize_ai` clears anything that is not 16 lowercase hex, and clears it on a non-team tab.
- A crafted `run` can only name an existing record of the same user. `snapshot_for` refuses a commit that is not on the accepted history, so no path and no arbitrary or foreign commit can be injected. The worst case: closing that tab removes the other tab's record, and its next restart starts a new run with one warning.
- AC-T11 coverage is enough. Remoteness is per window, `spawn_kind` leaves for `remote::spawn` before `start_run`, and `needs_check` checks `is_remote()` before `plugin_source`. The `cfg(not(test))` check in `plugin_source` only guards `plugin_tick` (no prefetch or cleanup from a remote window), and no test covers it; an acceptable gap. S8a must replace all three checks with the session's place.
- Left for P4-2b and S8a, listed correctly in the notes: monitor on the embedded copy, i18n "team copy" wording, the `is_remote` checks. The worker `--agent` prefix is the major finding above.

## Rule check P4-2a
| Rule | Result | Evidence |
|---|---|---|
| AC-T1 | pass | `kind_args` adds `--plugin-dir` for Plugin and Team on claude only (spawn.rs); every local start path goes through `needs_check` (open_new, restart, away `start_again`, switch `start`, restore); test `slash_ai_claude_gets_the_plugin_dir_and_no_prompt` and red proof 1 |
| AC-T2 (pinning) | fail | tab side passes: run record, `Need::Pinned`, restore/switch/restart, `forget_run` skips while another tab holds the run (team_start.rs:381-385). Worker side: one pin per orchestrator (major 1) |
| AC-T3 | pass | every check runs on the `plugin-check` thread; `Need::Current` uses `wait_first(FIRST_WAIT=20 s)`, then no plugin and one NoPlugin notice; test `slash_ai_claude_without_any_snapshot…` |
| AC-T11 | pass | `needs_check` and `spawn_kind` remote checks; `remote_ai_sessions_get_no_plugin_dir` (red proof B) |
| Flag order | pass | `native_leader_argv_keeps_mcp_config_before_the_plugin_dir` |
| SEC: run records / session `run` | pass | run_record.rs: no-follow fd open, regular file of this euid, ≤128 B, Oid parse, 0700/0600, rename without replace; session.rs:1315 16-hex check |
| Cleanup keeps live and pinned snapshots | pass | `pins()` of every record → `release_kept` and `cleanup_at_start`; running dirs kept by P4-1; spawn lock held in `finish` until the handler returns. The current tip is not kept (minor) |
| SEC-T3 | pass | `snapshot_for` exports the pinned commit again; it never swaps in another commit |
| SEC-T7 | pass (minor above) | cleanup only at the first `plugin_tick` |
| SEC-T8 | pass | the path comes only from `Snapshot.path`; the session file holds an id; argv gets two separate elements |
| USER-13 | pass | `need_of` and `needs_check` decide in code; a team never starts on another commit |
| BASE-16 | pass | reuses team.rs fd helpers, the Pending/Then machinery and the P4-1 API; capabilities entry added |
| BASE-51 | pass | 4 red proofs (AC-T1 kind_args, AC-T11 needs_check, worker pin, pins→cleanup) plus 1 recorded as unreachable; copies restored and compared with cmp |

## Files read
- ai/away.rs, ai/mod.rs, ai/restore.rs, ai/spawn.rs, ai/switch.rs, ai/team_start.rs, ai/run_record.rs, session.rs, orch/worker.rs, orch/tools.rs, orch/runtime.rs, orch/accounts.rs: read
- ai_team_tests.rs: read (new and changed tests, first ~600 diff lines); remote_ai_tests.rs, ai_switch_tests.rs, ai/team_native_tests.rs, place_audit_tests.rs, session_view_tests.rs: read (diff)
- ai/plugin_fixture.rs: read (function list only; test-only local git origin, no network)
- Callers and contracts followed: plugin_src.rs (public API, cleanup_with), app.rs notices, ui/status_bar.rs, ai/remote.rs spawn, app_workspace.rs close paths

## Re-check round 1

Verdict: **APPROVED**. All 7 findings are fixed and I found no new defect. Scope: the round-1 code for each finding (tools.rs pins/spawn_agent/resume_agent/AgentEntry, mcp.rs `key_of`/`leader_key`/on_end, runtime.rs `pin_run`/on_end, ai/mod.rs `pin_workers`, worker.rs `agent_id`, accounts.rs tracker, team_start.rs `start`/`starting_new`/`finish`/`start_cleanup`, mod.rs `open_new`, plugin_src.rs `current_commit`, app.rs:1572 place guard) and the developer's red proofs in the notes. Tests are not rerun.

| # | Finding | Status | Evidence |
|---|---|---|---|
| 1 | major AC-T2 global pin | fixed | `ToolEnv.pins` keyed by `leader_key(grant)` (tools.rs:165, 2482). `spawn_agent` takes the pin of `ctx.session`, the authenticated caller (tools.rs:2721-2729, 3548). `AgentEntry.pinned` is stored at spawn (2853), and `resume_agent` uses it (2697-2707). `pin_workers` pins by the bound token after every bind (mod.rs:1202), and the pin is dropped in the server's `on_end` (runtime.rs:316). Test `each_worker_starts_and_resumes_on_its_own_leaders_pinned_run` was red-proofed |
| 2 | major agent prefix | fixed | `Agent::agent_id` = `spawn::PLUGIN_NAME:<role>` (worker.rs:124), and both trackers use `agent_id()` (accounts.rs:1710, tools.rs:2860). The monitor keeps `vr-team:monitor` on the embedded copy, which is consistent. The `mon_detect`/`mon_collect` `vr-team:` transcript matchers stay for P4-2b as declared |
| 3 | medium CWE-150 | fixed | `finish` runs `sanitize(&f.text)` (team_start.rs:647); the U+202E test was red without it |
| 4 | minor record leak | fixed | `Got.fresh` → `forget_run` after the handler in `finish` (676-678). It covers a failed start, a failed reopen and a tab closed while it waited, and does nothing while a tab holds the run (each handler sets `s.run` before it returns) |
| 5 | minor SSH notice | fixed; my finding was not reachable | The command guard (app.rs:1572, place_table `team`/`ai.start_team` = LocalOnly "The AI team") answers first with the translated text. The new check in `start` (team_start.rs:188) is defence in depth, and a green mutation of it is expected. I withdraw the scenario |
| 6 | minor second tab dropped | fixed | `open_new` always queues its own check (mod.rs:877-885). `starting_new` looks only at `Then::New { team: true }` (team_start.rs:273-278) |
| 7 | minor current tip | fixed | `start_cleanup` adds `current_commit()` to `keep` (team_start.rs:361-366) and gives `release_kept` only the pins, which is right: the tip is on the branch anyway. `current_commit` is read-only (plugin_src.rs:377) |

## Rule check P4-2a (round 1)
| Rule | Result | Evidence |
|---|---|---|
| AC-T2 (pinning) | pass | the round-0 tab side, plus per-leader pins and per-entry resume (finding 1) |
| SEC-T7 | pass | pins + current tip kept; `the_start_cleanup_keeps_pinned_snapshots_only` extended |
| SEC-15 display filter | pass | finding 3 |
| AC-T1, AC-T3, AC-T11, flag order, SEC-T3, SEC-T8, run-record input, USER-13, BASE-16 | pass | unchanged from round 0; AC-T3 also gains side-by-side ordinary checks |
| BASE-51 | pass | `r1/*.keep` copies; red for findings 1, 3, 4, 6, 7; finding 5 recorded as unreachable, not claimed |
