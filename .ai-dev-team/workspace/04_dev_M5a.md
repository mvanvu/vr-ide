# M5a — Monitor role and spawn (developer notes)

Worktree: .claude/worktrees/m5a (branch team/m5a). Target dir: target-m5a.

## Progress
- 2026-11-30 08:22 started; read plan rev 5 (M5a row, AC-M5, Monitor worker section), threat model p3 (SEC-M1, SEC-M3, SEC-M5, SEC-M11), D114, USER-13, BASE §3.
- 08:35 read mcp.rs, tools.rs (Kind table, session_key, run_cwd, socket tests), worker.rs (spawn/launch/supervise, fake claude tests), mon_model.rs (Stage). Exhaustive Role matches exist only in mcp.rs (classify, test Echo) and tools.rs (session_key, run_cwd); runtime.rs, lifecycle.rs, team_start.rs only construct roles.
- 08:45 spike done (docs only, see below).
- 08:55 red tests written: mcp.rs (`a_monitor_token_works_only_inside_its_own_process_tree`, `leader_token_from_inside_a_monitor_tree_is_refused`), tools.rs (`the_monitor_role_may_call_only_report_findings`, `a_monitor_session_over_the_socket_sees_only_report_findings`), worker.rs (`a_monitor_gets_the_exact_argv_settings_env_and_cwd_below_the_shim`, `the_monitor_model_comes_from_its_stage`, `a_silent_monitor_is_stopped_by_group_after_ten_minutes`, `monitor_specs_are_validated_before_anything_is_written_or_started`).
- 09:20 red run (`cargo test -p vr-ide --lib --no-run`, before any code): `error: could not compile vr-ide (lib test) due to 48 previous errors` — E0599 no variant `Monitor` for `Role`, no `Kind::ReportFindings`, no `Worker::spawn_monitor`; E0425 no `monitor_key`, `MonitorSpec`; E0433 `Stage` not in scope.
- 09:35 code written in mcp.rs, tools.rs, worker.rs.
- 09:45 related tests `cargo test -p vr-ide --lib -- orch::worker orch::mcp orch::tools`: `test result: ok. 87 passed; 0 failed; 1 ignored` (all 8 new tests ok).
- 09:50 `rustfmt --edition 2024` on the three changed files only; `cargo fmt --check`: clean.
- 10:00 full `run-heavy.sh cargo test -p vr-ide --lib`: `2153 passed; 1 failed; 13 ignored`. The failure is `ai_switch_tests::continues_on_the_own_account_count_towards_the_cap` (ai_switch_tests.rs:1288, account-limit reset timing) — not mine: no changed file is on its path; not rerun (BASE-10). The 19 place_audit tests in the run: all ok.
- 10:05 `run-heavy.sh cargo clippy -p vr-ide --all-targets -- -D warnings`: `Finished dev profile`, exit 0.
- 10:10 `run-heavy.sh cargo test -p vr-ide --test remote_guard`: `test result: ok. 11 passed; 0 failed`.

## What changed
- `mcp.rs`: `Role::Monitor { scan_id, stage: mon_model::Stage }`; `classify` binds it as a worker tree (SEC-O5): a monitor token works only from its spawned tree, and a leader token from inside a monitor tree is refused.
- `tools.rs`: `session_key` Monitor arm → `monitor:<scan>:<stage>` (`monitor_key`, `stage_name`); `run_cwd` Monitor arm → refused ("the monitor runs no commands"); `Kind::allowed` rewritten default-deny: an exhaustive table (no wildcard) of (leader, worker, monitor) per kind, matched over every Role, so a new kind or role fails to compile until listed. Monitor → only `ReportFindings`; RunHeavy/HeavyStatus → Leader and Worker by name. `Kind::ReportFindings` declared (`report_findings {scan_id, stage: scan|draft, findings[≤32 objects], proposals[≤8 objects]}`), handler refuses "not available in this build yet; nothing was stored" until M5b.
- `worker.rs`: `MonitorSpec {scan_id, stage, digest, session}` (model by stage in code: scan sonnet, draft opus — USER-13), `monitor_settings_json`, `monitor_claude_args`, `monitor_command`, `validate_monitor`, `Worker::spawn_monitor(env, spec, brief)`. Spawn/supervise/launch share one path through a private `Job` (Task | Monitor); the worker path is unchanged except that its settings file is now written after the team copy is verified (same content). Monitor run: cwd digest folder (absolute, plain, real, this user's, 0700), `--permission-mode default --tools Read,Grep,Glob --add-dir <verified copy>`, stall 10 min, wall 20 min (shim group, SEC-O8), one token per stage (Role::Monitor), run files `worker-<pid>-<session>.*` so `runtime::sweep_run_dir` also clears a dead vr-ide's monitor files. Settings env `AI_DEV_TEAM_WORKER=monitor` and `--agent vr-team:monitor` match M10a's guard (worker_role / payload agent type).
- Paths with glob or rule characters (`*?[]{}()\!`, control chars) or a trailing slash are refused for the read rules, so a rule can never widen beyond the folder.

## Every entry path (BASE-23)
- Spawn: `Worker::spawn_monitor` only (runtime wiring is M6b). Calls: over the socket (tools/list + tools/call) and directly through `TeamTool::call` — both tested.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| monitor spawn, shim, token bind, run files | worker.rs `Worker::spawn` / `launch` | extended (shared `Job` path) |
| stage type | mon_model.rs `Stage` | reused |
| tree binding | mcp.rs `classify` / peer `Kind::Worker` | reused |
| tool table / role check | tools.rs `Kind` | extended |
| socket test harness | tools.rs / mcp.rs tests (`connect`, `rpc`, `tool_names`) | reused |
| fake claude | worker.rs tests `FAKE_CLAUDE`, `Rec` | reused |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff: only orch/mcp.rs, orch/tools.rs, orch/worker.rs (+ this notes file) |
| BASE-2 | pass | Role/Kind/settings shapes as plan rev 5; one documented deviation: no Grep(..)/Glob(..) rules and `//` absolute form (docs: such rules never match; see Spike) |
| BASE-3 | pass | 8 tests written first; red = 48 compile errors (09:20 line) |
| BASE-4 | pass | trimmed outputs in Progress |
| BASE-5 | pass | every test/clippy run through run-heavy.sh; nothing left running |
| BASE-6 | pass | English code and comments, no bug history |
| BASE-9 | pass | default-deny tool table, server-side refusal, path validation before the rule is built |
| BASE-10 | pass | related tests + the brief's runs; the one outside failure reported not mine, not rerun |
| BASE-11 | pass | no stash/checkout/reset |
| BASE-14 | pass | long runs as background tasks, turn ended while waiting |
| BASE-15 | pass | no process stopped |
| BASE-16 | pass | Reuse table |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | notes from 08:22, a line per step |
| BASE-23 | pass | Every entry path section |
| BASE-24 | pass | no git index command |
| BASE-25 | pass | `cargo fmt --check` clean (fmt half of the guard as briefed); `cargo clippy -p vr-ide --all-targets -- -D warnings` exit 0 (brief narrows the clippy half to vr-ide, only crate changed) |
| BASE-32 | pass | D114 (P3-D3 monitor native read-only, USER-13 code decides model/limits) kept |
| BASE-34 | pass | no blocked step |
| BASE-35 | pass | USER-13: model, stall, wall, allow list and deny list decided in code |
| BASE-38 | pass | rustfmt on the three changed files only |
| BASE-49 | pass | claude usage from docs only, no `--help` run |
| BASE-51 | pass | no temporary project edits |
| BASE-54 | pass | build dir `target-m5a` only, removed with `cargo clean --target-dir target-m5a` |
| BASE-55 | pass | as BASE-35 |
| AC-M5 | pass | argv + settings exact test; real-claude denial checks left to QC as planned |
| SEC-M1 | pass | read-only tools, settings allow/deny, cwd digest, no user settings (`--setting-sources=`) — worker.rs test |
| SEC-M3 | pass | monitor tools/list exactly report_findings, every other call refused server-side — tools.rs socket test |
| SEC-M5 | pass | the monitor has no git, board or merge tool (all refused) |
| SEC-O5 | pass | replay from a foreign tree refused; leader token inside a monitor tree refused — mcp.rs tests |
| USER-13 | pass | as BASE-35 |

n-a: BASE-7 (no commit) · BASE-8 (no dependency change) · BASE-12, BASE-13, BASE-17, BASE-21, BASE-22, BASE-27, BASE-29, BASE-30, BASE-31, BASE-33, BASE-40, BASE-41, BASE-42, BASE-43 (no outside system, data, secret or container) · BASE-20 (nothing removed) · BASE-26 (no rewrite) · BASE-28 (own code) · BASE-36 (no app scope change) · BASE-37 (no runtime defect) · BASE-39 (no schema) · BASE-44 (no fake adapter flow) · BASE-45 (criteria already in the plan) · BASE-46 (runtime evidence is QC's) · BASE-47 (no fixed value) · BASE-48 (no machine state) · BASE-50 (developer) · BASE-52 (no closing decision) · BASE-53 (no stored outside value)
COST: one background run per check, related tests before the full lib run.

## Open for QC / later rows
- QC (AC-M5): on a real claude, a monitor Write, Bash and a Read of `~/.claude/.credentials.json` are denied; reads inside the digest and the copy work (confirms the docs-only spike).
- M5b replaces the ReportFindings refusal; M6b wires `spawn_monitor` into the runtime.

## Spike: `--add-dir` and path-scoped rules in `-p` (docs only; the real check is QC)
Sources: code.claude.com/docs/en/permissions and /cli-reference, read 2026-11-30.
- `--add-dir`: "Add additional working directories for Claude to read and edit files. Grants file access". Read-only tools need no approval "within the working directory and additional directories". Edit is kept away by `--tools Read,Grep,Glob` and the bare-name denies.
- Path syntax: "`//path` Absolute path from filesystem root" vs "`/path` Path relative to the settings source". So the plan's `Read(<digest>/**)` with an absolute digest must be written `Read(//<digest>/**)`; code builds it as `Read(/` + absolute path + `/**)`.
- "`Write(path)`, `Glob(path)`, and `Grep(path)` rules don't match … A `Grep(docs/**)` deny rule doesn't stop Grep … use `Read(docs/**)` in place of `Grep(docs/**)`." So `Grep(<dir>/**)` / `Glob(<dir>/**)` allows would be accepted and never matched: they are left out, the two `Read(//…/**)` rules cover Grep and Glob. Deviation from the plan's literal list, made on the docs' word.
- A bare tool name in deny "removes the tool from Claude's context entirely": the deny list is bare names (Bash, Edit, Write, NotebookEdit, WebFetch, WebSearch, Agent, Skill).
- `--tools`: "Restrict which built-in tools Claude can use … The flag doesn't affect MCP tools" — report_findings stays reachable, every other MCP tool is refused server-side (Kind::allowed).
- `--permission-prompts none`: "Claude Code denies them instead" — a Read outside the two working dirs (e.g. ~/.claude/.credentials.json) prompts in `default` mode and is therefore denied.
- Result: no fallback needed on the docs' word; QC verifies on a real claude (AC-M5). Fallback stays as planned: copy the rule files into the digest folder and allow only cwd.
