# Plan review — team phase 2 (02_plan-p2.md, 02_threat-model-p2.md, 02_tasks-p2.md)

Verdict: **CHANGES_REQUESTED** — 4 blocking, 10 major, 8 minor.

Direction is sound. The plan moves the mechanical work into typed code: the board under a revision check, ff-only master after gates in an integration worktree, a git-write crate with an allowlist, Rust slots and watchdog. The model keeps the judgement. That is clearly better than the P1 prose path (the dev-team SKILL.md line 189 merge procedure) and fits the D100 limited-B split. Checked against `claude --help` (read-only): `--mcp-config`, `--strict-mcp-config`, `--permission-prompts none|host` (print only), `--input-format stream-json` (print only), `--agent`, `--session-id <uuid>`, `--plugin-dir`, `--permission-mode acceptEdits`, `--model` all exist. Not provable from help: whether a plugin agent is addressed as `vr-team:<role>` by `--agent`, and the limit event shape in stream-json. Both belong in the P2-12 spike.

## Blocking

B1. 02_plan-p2.md:3 — P2 has no spec. There are no Given/When/Then acceptance criteria, edge cases, or has_ui/security flags, yet 02_tasks-p2.md:22 (P2-16) verifies "AC (spec)", and every QC needs ACs to check against. Change: add an `## Acceptance criteria` section (AC-O1..n) covering at least: board import and render round-trip; ready set and caps; start→commit→verdict→merge with a failing gate leaving master unchanged; a worker limit switching the account; the board and agent tabs; restore; the prose fallback with no tools (B3); remote windows (M6). Reference them in the Rules column of each row.

B2. 02_plan-p2.md:7, 02_threat-model-p2.md:11 (SEC-O9), 02_tasks-p2.md:18 — with `--permission-prompts none --permission-mode acceptEdits`, every call that would prompt is denied. acceptEdits auto-allows only file edits. So the worker's `mcp__vr-ide__report_done` / `run_heavy` / `ask_leader` calls and any Bash (grep, cargo check) are denied, and Step B cannot work. The leader (interactive, unattended per D108) also gets a prompt for each `mcp__vr-ide__*` call. Change:
- Spawn argv carries a fixed allowlist: `--allowedTools mcp__vr-ide__report_done,mcp__vr-ide__run_heavy,mcp__vr-ide__ask_leader` plus the role's read-only Bash patterns, or `--settings <vr-ide-written json>` with `permissions.allow`.
- Decide `--setting-sources` (whether user and project settings, hooks and plugins load into workers).
- The leader launch (P2-9) adds `mcp__vr-ide__*` to its allow list.
- Reword SEC-O9 from "no args that widen permissions" to "exactly this fixed allowlist, from code, never from settings", with an argv test.

B3. 02_plan-p2.md:8, :24 and :3 ("everything keeps working without the tools") — the JSON board plus re-rendered markdown has no rule for divergence:
- (a) A leader running without the tools (plain `claude --resume`, vr-ide closed, an older vr-ide) edits `02_tasks*.md` by prose. The next render overwrites those edits.
- (b) The guard rule that denies Write/Edit on rendered files takes away the only board path a no-tools session has.
- (c) The one-time import of live boards runs while 02_tasks-remote.md is being edited by prose in this same run.

Change:
- The render header carries the hash of the rendered text. On open, a markdown hash that differs from the last render means the markdown wins: re-import it with a revision bump, or refuse and tell the user once. Never overwrite.
- The guard denies board edits only when the session was started with the tools (an env marker set by P2-9, for example `AI_DEV_TEAM_NATIVE=1`).
- Import only boards with no task in progress, or on the user's command.
- Add these as ACs and tests in P2-2 and the guard row (M8).

B4. 02_tasks-p2.md:12-15 — no row owns the app wiring: start and stop of the MCP server and run dir per vr-ide process, draining the mpsc channel on the UI thread, the scheduler and watchdog tick, and the children killed on exit. That code lands in `app.rs` / `event_loop.rs`. R28d (in progress) and R29 own `app.rs`, so the first developer to need it breaks the disjoint-files rule unnoticed. Change: add a row (for example P2-7b "orchestrator wiring") whose Files name `app.rs` / `event_loop.rs`, ordered after R28d and R29 merge (or with a named merge route), or confine the hook to a new file plus one line in each of those files, written in the row.

## Major

M1. 02_threat-model-p2.md:6-7 (SEC-O4/O5) — the leader token sits in a 0600 file under the state dir. Every worker runs as the same uid with a Read tool not confined to its worktree, so a confused or prompt-injected worker can read the leader config and call `merge_task` / `spawn_agent`. Role scoping then means nothing. Change: bind the role to the connection, not only the token. Read `SO_PEERCRED` on accept and walk `/proc/<pid>/stat` ppid up to a pid vr-ide spawned: the leader's PTY child gets the leader role, a worker child gets the worker role for its task. Refuse a leader token from any other process tree. State in the threat model that agents are in scope as confused deputies (the P1 model already counts "accidental edits by an agent"), and add the proof "worker reads the leader config and replays its token → refused".

M2. 02_plan-p2.md:6-7 — the Step B control loop is not specified:
- (a) How the interactive leader learns a worker finished. MCP server notifications do not wake the model, and `wait_agents` blocks the leader's turn and with it the user.
- (b) MCP per-call timeouts against `run_heavy` (up to `AI_DEV_TEAM_TIMEOUT` = 30 min) and `wait_agents`.
- (c) Result size against the 1 MiB frame cap: cargo test output exceeds it.

Change: define a wake path. Either vr-ide types one fixed plain-text line into the leader's PTY under the switch.rs SEC-30 rules (idle input box, no keys since), or the skill keeps its ScheduleWakeup checkpoint calling `agent_status`. Make `run_heavy` / `wait_agents` return within a bounded time (a handle plus `heavy_status`), with an output tail plus a log path. Spike the claude MCP tool timeout in P2-6.

M3. 02_plan-p2.md:9, 02_threat-model-p2.md:3-4 — "reuses vr-git's hardened runner" brings read-path config into writes. `crates/vr-git/src/cmd.rs:109-142` forces `core.hooksPath=/dev/null` and blanks every `filter.*.clean/smudge/process`. Consequences:
- An LFS repo gets raw blobs committed and pointers checked out.
- Commit hooks are skipped, against the P1 rule "never --no-verify".
- `commit.gpgSign` with `GPG_TTY=/dev/null` fails or blocks.

Also, the allowlist has no verb to bring the integration worktree to current master (SEC-O1 bans `reset --hard`; `checkout --detach <oid>` / `worktree add --detach` is missing). `merge --ff-only` in the main worktree moves whatever branch is checked out there.

Change: SEC-O1 names the write-path policy:
- Filters: run, or refuse the repo when `.gitattributes` names a filter.
- Hooks: run, or refuse when hooks exist.
- Identity: repo config.
- Signing: fail fast with a message.
- Add `checkout --detach <oid>` for the integration worktree.
- Before ff, require `symbolic-ref HEAD == refs/heads/<main>` in the main worktree.
- State the worktree locations (the persistent integration worktree reuses its `target/`).

M4. 02_plan-p2.md:8, 02_threat-model-p2.md:4 — `.ai-dev-team/` is tracked (only media and local.md are ignored), so `board-*.json` and the rendered markdown change in the main tree on every update. The leader still commits spec, plan and board on master, which contradicts SEC-O2 ("master moves only by fast-forward after gates") and makes the integration oid stale. Change: gitignore `board-*.json` (runtime) or decide that team-file commits go through a tool. Word SEC-O2 as "code merges" with an explicit team-files exception, and on a ff race rebuild the integration merge from current master (a bounded retry).

M5. 02_threat-model-p2.md:10, :13 — two vr-ide windows or instances on one repo each get a socket and a scheduler: double `start_task`, double merges. And after a vr-ide exit or crash, rows stay `running` with no process. Change:
- One orchestrator per repo: an flock on `.ai-dev-team/orchestrator.lock`, held for the process lifetime. A second instance is a read-only board viewer.
- On start, reconcile runtime fields (`running` with no live pid becomes paused, resumable by session id).
- Children get `PR_SET_PDEATHSIG`, so a SIGKILLed vr-ide leaves no workers.
- Add these as SEC-O8/O11 proofs.

M6. 02_plan-p2.md:16-21 — remote windows are not covered. The team features run local git and processes on a folder that, in an SSH window, is a server path (SEC-R8). R35 sweeps every registered command, AI start and process spawn in strict mode. Change: state "team tools, board tab and spawn are unavailable in a remote window (local repo only)", add `// place:` markers or refusals in P2-6/P2-9/P2-11/P2-12, and sequence with R35 (whichever merges second updates the sweep).

M7. 02_plan-p2.md:16-21 and the board Files column — file overlaps missing from the plan:
- `lib.rs`: P2-1 vs R28d (running).
- `ai/spawn.rs`: P2-9 vs R25.
- `ai/mod.rs`: P2-11 vs R25.
- `ui/ai_view.rs`: P2-13 vs R25.
- `ai/switch.rs`: P2-9 vs P2-14, which have no dependency between them. Add P2-9 to P2-14's Depends on.
- `team/tools.rs`: P2-8 registers start/commit/verdict/merge tools but does not list the file.
- `main.rs`: the `mcp-bridge` dispatch is missing from P2-6.
- `README.md`: P2-16 vs R32.

Add these to the overlap section and the Files and Depends on cells.

M8. 02_tasks-p2.md:16 — missing owners:
- (a) The guard rule for rendered boards (`assets/team/vr-team/hooks/leader-guard.py` plus check-team.py tests). No row lists it.
- (b) The Step B worker text (agents/*.md: report_done / ask_leader, no board edits). P2-10 is Step A only and lands before P2-12.
- (c) The `ask_user` UI surface (notice or dialog). P2-7 has only `tools.rs`.

Change: put (a) into P2-10's Files, add P2-10b after P2-12 for (b), and give (c) to P2-11 or P2-13.

M9. 02_tasks-p2.md:7-22 (Verify with) — the verify cells are descriptions, not commands. Change: name each command, for example `cargo test -p vr-git-write`, `cargo test -p vr-ide team::board team::store`, `cargo test -p vr-ide --test team_content`, plus `cargo clippy -p <crate> -- -D warnings` and the guard. P2-7 carries SEC-O5/O7/O12 but no `security` tag: add it, and use an opus reviewer.

M10. 02_tasks-p2.md:14, :18 and SEC-O3 — sizing and schema:
- P2-8 (worktree lifecycle, commit scope, verdict, integration merge, gates, ff, cleanup, tool registration) and P2-12 (supervision, stream parser, send/wait/status, stall kill, resume) are each more than one agent context. Split them: P2-8a lifecycle and commit, P2-8b merge and gates; P2-12a supervisor and argv, P2-12b stream-json parser and tools.
- SEC-O3 and P2-3 match against the row's Files, but the Files cells are prose ("+ tests", "i18n", "files named by the findings"). The board JSON needs a normalized `files: [repo-relative glob]` field, with import rules for the prose forms and refusal of unparseable cells, defined in P2-1 and P2-2.

## Minor

m1. 02_plan-p2.md:6 — put the socket under `$XDG_RUNTIME_DIR` when it is set (tmpfs, per user) and assert the path is under 108 bytes.
m2. 02_plan-p2.md:6 — the leader loads `--mcp-config` without `--strict-mcp-config`. A user server already named `vr-ide` collides. Use a unique server name, for example `vr-ide-team`, and note the precedence.
m3. 02_tasks-p2.md:18 — a limit cannot be triggered on demand. Make the spike opportunistic (record when one occurs), with the limits.rs text matcher on the `result` text as the fallback acceptance.
m4. 02_tasks-p2.md:12 — the real `claude -p` bridge check spends an account. Mark it as a QC step on a scratch repo per D103, not a developer verify.
m5. 02_threat-model-p2.md:12 — SEC-O10 should say that cross-account resume relies on the history symlink (`ai/history.rs` shared `projects`) being checked before the switch, as switch.rs SEC-28 does.
m6. 02_threat-model-p2.md:14 — SEC-O12 gives no rate numbers. State them, for example one question open per session and 10 per hour.
m7. 02_plan-p2.md:9-10 — a new top-level `team/` module next to the existing `ai/team.rs` and `monitor.rs` invites confusion. Use `orch/`, or document the split.
m8. 02_plan-p2.md:7 — never use `--bare` (it drops OAuth, and the accounts are OAuth) or `--no-session-persistence` (it breaks resume by id). Consider `--max-budget-usd` per worker.

## Round 2

Verdict: **CHANGES_REQUESTED** — 0 blocking, 3 major (all new in rev 2, cheap to fix), 4 minor.

All round-1 findings are resolved:
- B1: ACs AC-O1..O12 added, with flags (02_plan-p2.md:5-20).
- B2: permissions are written by code: leader allow plus worker settings json (:33-37, SEC-O9).
- B3: hash header, markdown wins, guard gated on AI_DEV_TEAM_NATIVE, import only when idle (:38-43, AC-O2/O10).
- B4: wiring row P2-0 (:56).
- M1: peer-tree role binding (:27, SEC-O5).
- M2: bounded calls and handles; the wake path is the ScheduleWakeup checkpoint (:28, :32).
- M3: own runner, checkout_detach, HEAD check (:44-50).
- M4: board JSON gitignored; the team-file exception is explicit (:51, SEC-O2).
- M5: orchestrator lock, reconcile on start, PDEATHSIG (:52-55).
- M6: local only (:57, SEC-O13).
- M7: overlap list and merge routes (:68-80).
- M8: guard in P2-10, P2-10b, ask notice in P2-11.
- M9: verify commands and the security tag (but see N2).
- M10: rows 8a/8b and 12a/12b; files globs.
- m1–m8: all applied.

### New in rev 2

N1 (major) 02_tasks-p2.md:8,12,13 — wave 1 runs P2-1, P2-5 and P2-6 in parallel. All three add modules under `src/orch/`, but only P2-1 creates `orch/mod.rs`. P2-5 (`heavy`, `watchdog`, `tests/heavy_tests`) and P2-6 (`mcp`, `mcp_proto`, `peer`) must add `mod` lines to it and do not list it. The `src/orch/tests/` folder also needs a module file. P2-2, P2-3 and P2-7 add lines too. This is the registration-file overlap the dev-team SKILL forbids. Change: P2-1 writes every `pub mod` line of the plan into `orch/mod.rs` and `orch/tests/mod.rs` up front, as empty stub files, so the later rows only fill their own files. Alternatively, P2-5 and P2-6 wait for P2-1 and list `orch/mod.rs` under the merge route.

N2 (major) 02_tasks-p2.md:9,10,12,15,26 (Verify with):
- (a) `cargo test` takes a single test-name filter before `--`. `cargo test -p vr-ide --lib orch::heavy orch::watchdog` (P2-5) and `... session restore` (P2-15) fail with an argument error. Use `cargo test -p vr-ide --lib -- orch::heavy orch::watchdog`.
- (b) The tests are placed in `src/orch/tests/<x>_tests.rs`, so their paths are `orch::tests::store_tests::…`. The filter `orch::store` is a substring match on the full test path, so it matches none of them and the run "passes" with 0 tests. The same holds for sched, heavy and tools.

Change: filter on the real module path (`orch::tests::store_tests`), or keep the tests inside each module. Have each verify note the expected count, so that "0 passed" fails.

N3 (major) 02_plan-p2.md:34, :54 vs AC-O10/AC-O12 — a second vr-ide on the same repo is a read-only viewer. A team tab started in that instance would still get `AI_DEV_TEAM_NATIVE=1` and the MCP config, with tools whose writes are refused, so its leader cannot update the board. Its guard (the env is set) also denies markdown edits: the leader is stuck. Change: P2-9 sets the env and the MCP config only when this process holds the orchestrator lock. Otherwise the leader starts on the prose path, with one notice. Add this case to AC-O12 and to P2-9's verify.

N4 (minor) 02_plan-p2.md:41, SEC-O11 — the divergence rule needs two more details:
- Re-import keeps the runtime fields (pids, session ids, handles), matched by row ID; otherwise a prose edit orphans running workers.
- The render compares the markdown's hash with the last render under the flock immediately before the write (compare-and-swap). A prose edit landing between the read and the rename is then not lost.

Add one test of each to P2-2.

N5 (minor) 02_plan-p2.md:39, :49 — in this repo `.claude/worktrees/` is ignored only through `.git/info/exclude`, and P2-2's `.gitignore` names only this repo. For other projects, the ignore lines (`workspace/board-*.json` in `.ai-dev-team/.gitignore`, `.claude/worktrees/`) must come from the team resolve snippet (team-paths.md §47, a P2-10 file) or from vr-ide at board creation. Name which one.

N6 (minor) 02_plan-p2.md:44 — "own runner" should state that only the hooks and filters policy differs from vr-git. The rest of FIXED_ENV and FIXED_CONFIG still applies (GIT_* scrubbed, `core.fsmonitor=false`, `protocol.allow=never`, `GIT_LITERAL_PATHSPECS=1`, pager `cat`). SEC-O1's proof should include a planted `core.fsmonitor` that does not run.

N7 (minor) 02_plan-p2.md:35 — the worker Bash allowlist "cargo/git read-only/test runner from the profile" lets a worker run the test suite outside `run_heavy`, which bypasses the slots (COST). Change:
- Allow only the light commands (`cargo check` and `cargo fmt` on its own crate, `git status/diff/log`); heavy runs go only through `run_heavy`.
- State where a worker writes its notes: `$TEAM_WS` is outside the worktree, and `acceptEdits` denies writing there. Either the worktree copy plus a leader move (the existing SKILL fallback), or have `report_done` carry the notes text.

## Round 3

Verdict: **APPROVED** — 0 blocking, 0 major, 2 minor (fix them when the rows are briefed; no new round needed).

N1–N7 are resolved:
- N1: P2-1 writes all mod lines and stubs, and P2-2/P2-3/P2-5/P2-6 now depend on P2-1 (02_tasks-p2.md:3, :8, :12-13; plan :23, :63-64).
- N2: tests live inside modules, the filters come after `--`, and a run of 0 tests fails (tasks :4; every Verify cell). Each filter now matches its module path (`ai::team`, `orch_board`, `session`).
- N3: the native env, the allow rule and `--mcp-config` are given only to the holder of the orchestrator lock (plan :34, AC-O12, SEC-O11, P2-9 verify).
- N4: re-import keeps runtime fields and the render is compare-and-swap (plan :41, SEC-O11, P2-2).
- N5: vr-ide writes the ignore lines (plan :42, P2-2).
- N6: the runner keeps vr-git's hardening apart from hooks and filters (plan :45, SEC-O1).
- N7: workers get light Bash only, and their notes travel in report_done (plan :35, SEC-O9, P2-12a/12b).

Minor:
- N8: 02_tasks-p2.md:11, :16 — no row adds the `vr-git-write` dependency to `crates/vr-ide/Cargo.toml`. Other rows may need new dependencies too (libc/nix for SO_PEERCRED and PDEATHSIG in P2-5/P2-6; a JSON crate in P2-2). Those edits also change `Cargo.lock`, which parallel rows share. Fix: P2-1 adds every planned dependency line (the second-wave rows then fill only their own files), or name `crates/vr-ide/Cargo.toml` + `Cargo.lock` in the Files cells with the second-merger route.
- N9: 02_tasks-p2.md:1 — the board header still says "plan 02_plan-p2.md rev 2". Change it to rev 3.
