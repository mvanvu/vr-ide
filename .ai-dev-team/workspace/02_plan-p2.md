# Team phase 2 — native orchestration (D100, D108, D109). Revision 3 after review_plan-p2.md (round 1 B1–B4, M1–M10, m1–m8; round 2 N1–N7 applied).

## Spec
Goal: vr-ide does in code what the leader LLM does today by following prose — board state, ready-set scheduling, worktrees, commits and gated merges, heavy slots, watchdog, team-wide account switch, board and agent panels. The LLM keeps judgement: spec, plan, briefs, verdict merging, user questions. Everything keeps working when the tools are missing; the P1 prose path stays valid.
Flags: has_ui = yes (board tab, agent tab, ask notice); security_sensitive = yes (git writes, local endpoint, process supervision, accounts).
Out of scope: remote (SSH) windows (team features are local-repo only); a hostile process running as the same user (as P1). Agents are in scope as confused deputies: a worker may read any file the user can and act on injected text.

### Acceptance criteria
- AC-O1 Import and render: Given a markdown board with no task in progress, When the user runs "Team: Import Board" (or a tool session opens a board with no JSON yet and no row in progress), Then board-<feature>.json holds every row and re-rendering gives the same table (round-trip test on every live 02_tasks*.md).
- AC-O2 Divergence: Given the markdown was edited by prose after the last render (hash in the header differs), When vr-ide next opens the board, Then the markdown is re-imported with a revision bump (or refused with one notice when unparseable) and is never overwritten.
- AC-O3 Ready set: next_ready returns only rows whose dependencies are done, whose files do not overlap a running row, within max_agents / max_verifiers, and security rows only after the threat model exists.
- AC-O4 Git lifecycle: start_task → developer work → commit_task (only named files) → report_verdict APPROVED → merge_task merges in the integration worktree, runs the guard and post-merge tests, then fast-forwards master; a failing gate leaves master unchanged and the row in fix.
- AC-O5 Heavy and watchdog: run_heavy shares slots with run-heavy.sh both ways and returns within the MCP timeout (handle + heavy_status); a stalled child is killed by process group and the row marked stalled.
- AC-O6 Workers (Step B): spawn_agent starts a headless worker in the task worktree that can use exactly its allowed tools; report_done reaches the board; the leader learns of it at its next checkpoint through agent_status.
- AC-O7 Account limit: a usage limit on any worker pauses scheduling, resumes each affected worker by session id on the next account (no account held twice), and leaves the leader tab as it is.
- AC-O8 UI: the Board tab shows the live board read-only and refreshes on change; the Agent tab shows a worker's stream; ask_user shows one notice the user can answer; all text sanitised; light/dark, window and --tui (USER-2).
- AC-O9 Restore: board and agent tabs come back after a restart (only tab kind + task ID stored).
- AC-O10 Prose fallback: a leader started without the tools (plain claude, older vr-ide, vr-ide closed) runs the P1 prose path unchanged, and the guard does not deny its board edits.
- AC-O11 Remote window: in an SSH window the team command, board tab and tools are unavailable with one notice; nothing runs on the local machine against a server path.
- AC-O12 One orchestrator per repo: a second vr-ide on the same repo gets a read-only board view and its team tabs start on the prose path (no native env, no MCP config, one notice); after a crash, rows left running are reconciled to paused on next start.

## Architecture
- **Module:** `crates/vr-ide/src/orch/` (not `team/`, to stay apart from P1's `ai/team.rs` launcher and the monitor). P2-1 writes all `pub mod` lines and stub files up front; tests live inside each module.
- **Control channel:** an MCP server inside vr-ide.
  - The leader gets `--mcp-config <run>/<sid>.json` (0600, no-follow, rewritten each start). It names one stdio server `vr-ide-team` whose command is `current_exe() mcp-bridge --socket <run>/<pid>.sock`.
  - `<run>` = `$XDG_RUNTIME_DIR/vr-ide` when set, else `<state>/team/run`; 0700, owner-checked; socket path asserted < 108 bytes.
  - Roles are bound to the connection, not only the token (M1). On accept, vr-ide reads SO_PEERCRED and walks /proc ppid up to a pid it spawned. The leader's PTY child tree may use the leader token. A worker's tree gets only its worker role for its task. A leader token from any other tree is refused.
  - Frames ≤ 1 MiB. Long work never blocks a call (M2): `run_heavy` and `wait_agents` return within a bounded time (default 50 s; the claude MCP timeout is spiked in P2-6) with a handle; `heavy_status` and `agent_status` poll it. Results carry a 16 KiB output tail plus a log path.
  - Tools:
    - leader: board_list, board_add_task, board_update_task, board_set_status, next_ready, start_task, commit_task, report_verdict, merge_task, run_heavy, heavy_status, spawn_agent, agent_status, agent_send, wait_agents, ask_user
    - worker: report_done, run_heavy (cwd forced to its worktree), heavy_status, ask_leader
- **Wake path (M2):** the skill keeps its ScheduleWakeup watchdog checkpoint. At each checkpoint the leader calls agent_status / next_ready. vr-ide never types into the leader's terminal.
- **Permissions (B2):** written by code, never taken from settings.
  - Leader: the P1 `--settings` JSON gains `permissions.allow: ["mcp__vr-ide-team__*"]`, and the env gets `AI_DEV_TEAM_NATIVE=1` — both, and `--mcp-config`, only when this process holds the orchestrator lock.
  - Worker spawn argv: `claude -p --input-format stream-json --output-format stream-json --session-id <uuid> --plugin-dir <verified copy> --agent <role id from the spike> --mcp-config <worker cfg> --strict-mcp-config --settings <vr-ide worker json> --permission-prompts none --permission-mode acceptEdits --model <row model>`. The worker json allows exactly its MCP tools plus light Bash only (`cargo check` / `cargo fmt` on its crate, `git status/diff/log`); heavy runs only through run_heavy. Workers edit only inside their worktree; their notes travel in report_done and vr-ide writes them to $TEAM_WS.
  - `--setting-sources` is decided by the P2-12a spike: the default is no user hooks or plugins in workers.
  - Never `--bare` (it drops OAuth) or `--no-session-persistence` (it breaks resume by id).
- **Board (B3, M10):**
  - `.vr-team/workspace/board-<feature>.json` (gitignored, M4) is the source of truth while tools run: schema version, revision, rows with today's columns, a normalized `files: [repo-relative glob]` and runtime fields. It is written temp+rename under flock with a revision check.
  - `02_tasks*.md` is re-rendered after every change, with a header `rendered by vr-ide rev=<n> sha256=<hash of the table>`.
  - Divergence → markdown wins (AC-O2). Re-import keeps runtime fields matched by row ID; the render re-checks the markdown hash under the flock right before the rename (compare-and-swap).
  - Ignore lines (`workspace/board-*.json` in `.vr-team/.gitignore`, `.claude/worktrees/`) are written by vr-ide at board creation when missing, so other projects get them too.
  - Import only on the user's command, or when no row is in progress.
  - Prose Files cells are normalized by fixed rules ("+ tests" → sibling tests dir; "i18n" → the i18n files); an unparseable cell is refused with its row number, and the row stays unschedulable until fixed.
- **Git writes (M3, M4):** new crate `crates/vr-git-write` with its own runner. Only the hooks and filters policy differs from vr-git; the rest of FIXED_ENV / FIXED_CONFIG stays (GIT_* scrubbed, `core.fsmonitor=false`, `protocol.allow=never`, `GIT_LITERAL_PATHSPECS=1`, pager cat).
  - Hooks and filters run as configured; identity comes from repo config.
  - When `commit.gpgSign` is set and signing would prompt, it fails fast with one message.
  - Verbs: worktree_add/remove, checkout_detach(oid) (integration worktree only), commit_files (named files only), merge_no_ff, merge_abort, ff_only, branch_delete.
  - Branches match `team/[A-Za-z0-9._-]{1,40}`; paths are repo-relative after `--`.
  - Worktrees: tasks under `.claude/worktrees/<id>`; one persistent integration worktree `.claude/worktrees/_integration` that reuses its target/.
  - Merge flow: checkout_detach(master) in the integration worktree → merge_no_ff task branch → gates (guard + post-merge tests in a heavy slot) → check the main worktree's `symbolic-ref HEAD == refs/heads/master` and that master is unchanged → `merge --ff-only <gated oid>` in the main worktree. On a race, rebuild from current master (≤ 2 retries).
  - Team files (`.vr-team/**` except board-*.json) are still committed by the leader on master as today: the one explicit exception to ff-only.
- **Process supervision (M5):**
  - Every child gets its own process group, PR_SET_PDEATHSIG, a wall limit, SIGTERM→SIGKILL, and is killed on vr-ide exit.
  - One orchestrator per repo via flock on `.vr-team/orchestrator.lock` for the process lifetime; a second instance is a read-only viewer.
  - On start, reconcile runtime fields: running with no live pid → paused, resumable by session id.
- **App wiring (B4):** `orch/runtime.rs` owns server start/stop, the mpsc drain, scheduler and watchdog ticks, and the exit kill. It is hooked by one call line each in `app.rs` and `event_loop.rs`, in row P2-0 (after R28d merges; R29 merge route below).
- **Remote windows (M6):** the team command, board tab, tools and spawn refuse in a remote window (`// place: local-only` marker + one notice), sequenced with R35's place sweep.
- **UI:** Board tab `ui/orch_board.rs`, Agent tab `ui/orch_agent.rs`, ask notice in the board tab; strings via `ui/safe_text.rs`.

## Order
- Critical path: P2-1 → P2-2 → P2-7 → P2-8a → P2-8b → P2-10 → P2-16.
- Wave 1 (parallel, disjoint files): P2-1, P2-4.
- After P2-1 merges (orch/mod.rs + stubs): P2-2, P2-3, P2-5, P2-6 in parallel. After B1 merges: P2-11.
- P2-0 after R28d merges and before P2-9.
- Step B: P2-12a → P2-12b → P2-10b, P2-13, P2-14.
- First visible slice: P2-1 + P2-11 (read-only board tab).

## Overlap with in-flight work (sequence or merge route)
- `lib.rs`: P2-1 vs R28d (running) → P2-1 adds its mod line; the second merger resolves (one-line conflict).
- `app.rs` / `event_loop.rs`: P2-0 after R28d; R29 vs P2-0 → second merger resolves (one call line).
- `ui/ai_view.rs`: B1 (in review) → P2-11 and P2-13 start after B1 merges; R25 vs P2-13 → P2-13 after R25 or second merger resolves.
- `ai/spawn.rs`, `ai/mod.rs`: P2-9 / P2-11 vs R25 → the second merger resolves.
- `ai/switch.rs`: P2-9 before P2-14 (dependency).
- `orch/tools.rs`: P2-7 creates it; P2-8a/P2-8b/P2-12b add their tools in sequence (dependencies).
- `main.rs`: P2-6 (`mcp-bridge` dispatch).
- `session.rs`: P2-15 after R29.
- `README.md`: P2-16 vs R32 → second merger resolves.
- i18n en/vi: P2-9, P2-11, P2-13, P2-14 → second merger resolves.
- R35 (place sweep): whichever of R35 / P2-6 / P2-9 / P2-11 / P2-12a merges second updates the sweep.
- None with commands/remote.rs, remote/*, folder_picker.rs, place*.rs, ui/welcome.rs.

## Risks
- Stream-json limit shape drift: pinned parser plus the limits.rs text fallback; the spike is opportunistic.
- How `--agent` names a plugin agent (spike in P2-12a).
- The claude MCP call timeout (spike in P2-6).
- Integration worktree disk use (one persistent target/).
- `-p` workers lose interactive features (ask_leader covers this).
- Real claude checks spend an account: done as QC steps on a scratch repo per D103, not as developer verifies.
