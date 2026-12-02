# Review P2-final: cross-task review of native team orchestration (master ba84597)

## Verdict: CHANGES_REQUESTED (0 Blocker, 0 High, 3 Medium, 5 Low)

The per-task reviews hold up across the seams. I found no deadlock path, no worker path to a
leader-only tool, no board field that becomes argv or a path without validation, no git write
outside vr-git-write, and no team entry point that a remote window can reach. Shutdown kills every
child it started. Three Medium items are left. Two are small code fixes (M1, M3). One is an AC that
has no production path (M2): implement it or amend the AC.

## Findings

### M1 (Medium): a leader's ask_user question is never dropped, and every leader shares the session key `leader`
`orch/tools.rs:332` (`Role::Leader => "leader"`), `orch/tools.rs:1237` (`drop_session`),
`orch/tools.rs:1254`, `orch/runtime.rs:435` (`refresh_ask`).

Production code calls `drop_session` only for workers (`tools.rs:2727`, in the pump). The only
callers of `drop_session("leader")` are tests (`commands/team.rs:468`, `runtime.rs:2167`). When a
leader exits, its open question stays in the `AskBook`. This happens when the tab is closed or
restarted, when the leader tab switches account, when the leader crashes, or when the leader's
`ask_user` call times out and the model never calls `check`.

Failure scenario:
1. Leader A calls `ask_user`. The user is away, and A's tab is restarted or switched to another
   account.
2. The Board tab keeps showing A's question. The doc comment of `refresh_ask` says a question
   "also goes when its session ends". For leaders that never happens.
3. The new leader run calls `ask_user` and is refused with "this session already has an open
   question (ask-N)". It cannot ask its own question until the user answers the stale one. If the
   user answers, `answer_ask` reports "answered", and the answer goes to whichever leader next calls
   `check ask-N`.
4. Two team tabs on one repo are allowed (only a start in flight is deduplicated). Both tabs share
   the key `leader`, so the following all apply across them:
   - tab B can collect the answer to tab A's question (ids are sequential);
   - tab B cannot ask while tab A has a question open;
   - both tabs share one 10-per-hour budget.

   This breaks SEC-O12 ("answers go only to the asking session").

Fix: key leaders by their grant, e.g. `leader:<grant key>`. Carry the mcp session key in `CallCtx`,
or bind the role to the token. Call `drop_session` for that key when the grant is retired
(`team_start::retire`) and when the leader's process exits.

### M2 (Medium): AC-O5 "the row marked stalled" has no production path
`orch/runtime.rs:599-660` (`tick`: stalled pids become notices only), `orch/tools.rs:2713-2730`
(`pump`: exit recorded, the row is not touched), `orch/board.rs:60` (no stalled status).

The watchdog kills the stalled group, and the result reaches only:
- a "team.stalled pid" notice;
- `agent_status` (`stalled: true`);
- the Agent pane.

The row stays `in progress` and keeps its files reserved in `next_ready` (`running_of`,
`tools.rs:531`). P2-16 reworded docs/team.md to match the code, but AC-O5 in 02_plan-p2.md still
says "the row marked stalled". The P2-17 class of gap applies: no test checks the AC as written.

Failure scenario: a worker hangs and is killed after the stall limit. The Board tab shows the row
`in progress` with no live agent. Nothing on the board changes until the leader reaches its next
checkpoint. If the leader is itself waiting in `wait_agents` or `ask_user`, the user sees a healthy
row.

Fix options:
- In `pump`, when `exit.stalled`, `mark_row` the row to `blocked (worker stalled, killed)` (or
  `paused`), the way `AgentMismatch` does at `tools.rs:2738`.
- Or amend AC-O5 in the plan and record the decision.

### M3 (Medium): restarting the runtime leaves running native leaders on a dead token, with no notice
`orch/runtime.rs:895-930` (`stop` / `step`: an orchestrator is dropped when the first root changes,
the window turns remote or the root goes away), `ai/team_start.rs:385` (grant bound to that server).

A native leader keeps:
- `AI_DEV_TEAM_NATIVE=1`;
- an `--mcp-config` pointing at `vr-ide-<pid>.sock` with a token from the old server.

When the runtime is restarted for the same repo, the new server listens on the same path but does
not know the token, so the leader's bridge is refused. The guard still denies board edits under the
native env. The leader can neither use the tools nor take the prose path. The skill tells it to stop
and ask for a restart, but vr-ide neither restarts the tab nor gives a notice. Workers of the old
runtime are killed (`dog.shutdown`), which is right.

Failure scenario: a user with a running native team adds or reorders workspace folders so that
`workspace.primary()` changes, then changes it back. The orchestrator stops and starts again. The
leader tab's next tool call fails and the team stalls.

Fix: when the orchestrator is stopped or replaced, retire every session's `team_grant`. Then show
one notice: "team tools restarted: restart the team tab". Optionally offer Enter-restart, which
already issues a new grant.

### L1 (Low): an in-flight call keeps the orchestrator lock after `stop`
`orch/mcp.rs:628-643`, `orch/runtime.rs:683-692`.

`McpServer::drop` joins only the accept thread. A call thread in `run_bounded` holds
`Arc<dyn Tool>`, then `Arc<ToolEnv>`, then `Access::Owner(Arc<OrchestratorLock>)`. Examples:
- `ask_user` or `wait_agents` waiting up to 45 s;
- a `merge_task` job running git.

Failure scenario: the runtime stops and is restarted at once in the same process. M3's root
change-back is one way. The flock is still held through the old fd, so the new instance comes up
as a viewer of its own repo, and its leaders start on the prose path. It takes over after the next
`PROBE_EVERY`.

Separately, a merge job that is running when `stop` happens sees its gate fail, because the
watchdog refuses new spawns. The row then goes to `fix` for a reason that is not the task's.

### L2 (Low): `<run_dir>` and the heavy log dir are never swept
`orch/mcp.rs:174` (`clear_stale` removes only this pid's socket), `orch/worker.rs:618` (worker run
files are named per session), `orch/runtime.rs:266` (`prune_logs` runs only at start).

Leftovers accumulate in `$XDG_RUNTIME_DIR/vr-ide`:
- after a SIGKILL or crash: `vr-ide-<pid>.sock`, `leader-*.json` and `worker-*.mcp.json` /
  `*.settings.json`;
- also on a normal exit, because `Orchestrator::drop` does not join the worker supervisor threads
  that unlink the run files after the reap.

The tokens in those files are dead, so this is clutter, not a credential leak. Heavy logs grow
without bound during one long session.

### L3 (Low): every leader shares one connection budget of 4
`orch/mcp.rs:753` (`Tree::Leader(_) => LEADER_TREE`), `mcp.rs:494`.

All leader trees count against one `MAX_PER_TREE` = 4. A fifth open team tab, or a leader whose
bridge reconnects while 4 are open, is refused "connection limit" and stays on a dead tool list.
The cause is the same as in M1: leaders are not told apart.

### L4 (Low): the git timeout cap of 40 s covers hooks and also applies to the background merge job
`orch/tools.rs:81,172`.

`cfg.git.timeout` is capped at `GIT_LIMIT` so that `commit_task` fits in the 50 s call. The cap
includes `pre-commit`, `post-merge` and `post-checkout` hooks, which SEC-O1 runs as configured. It
is also applied to the merge job, which returns a handle and does not need it.

Failure scenario: a repo whose pre-commit hook takes more than 40 s (fmt plus clippy) can never
`commit_task`. The group is killed every time, with a timeout error.

Fix:
- give the merge job its own longer limit;
- document the 40 s hook budget, or make `commit_task` return a handle.

### L5 (Low): `heavy::local_md` runs git without vr-git's fixed environment, on the UI thread
`orch/heavy.rs:117` (called through `HeavyConfig::from_env` in `Orchestrator::start_with`, on the
UI pass).

The call is a plain `git rev-parse --git-common-dir`:
- inherited `GIT_*` variables are not scrubbed, so `GIT_DIR` can point it at another repo's
  `local.md`;
- there is no timeout, so a hung filesystem stalls the UI at runtime start.

It only reads. Use `runtime::git_in` (which scrubs `GIT_*` and sets `core.fsmonitor=false`) plus a
bound, or read `.git` / `commondir` directly.

## What I checked

- **Lock order.** Locks in play:
  - `ToolEnv.boards` with the workspace flock;
  - `accounts` (`Arc<Mutex<TeamAccounts>>`);
  - `agents` (state, `e.run`, `e.worker`);
  - `asks`;
  - `merge`;
  - `workers`;
  - mcp `grants`, then `live`;
  - `OrchestratorLock.reconciled`, then the flock;
  - the P1 team lock in `Worker::spawn`.

  `spawn_agent` and the accounts thread both go accounts, then team lock, then boards/flock. No
  path goes the other way: `park_row` and `notice` run after the accounts guard is dropped,
  `pause_agent` waits on `finished()` with no lock held, and the pump never takes accounts.
  `board_set_status` looks up `merge` before the store, as documented. Git never runs inside
  `with_board`. The UI thread uses `try_reload`; `import_boards` and `open_boards` block on the
  flock, which is accepted because no holder keeps it across git, heavy work or waits. No deadlock
  path found.
- **Shutdown.**
  - `exit_with` runs `ai::shutdown`, which drops the leader PTYs and their grants. Each grant's
    Drop removes its config, and `retire` revokes the token.
  - The App drop then runs `Orchestrator::drop`, which drops the server (socket unlinked,
    connections shut), then runs `dog.shutdown(2 s)` (TERM, then KILL by group, `stopping` flag
    against late spawns), then joins the accounts thread. The lock is released last (field order).
  - Shimmed children watch vr-ide through a pidfd. git children use `setsid` with PDEATHSIG from
    the thread that waits on them.
  - Gaps: L1 and L2.
- **Trust boundaries.**
  - *Workers and leader-only tools.* `Kind::allowed` is checked both in the registry and in
    `call`. A worker tree gets only `Role::Worker` bound to one task. The leader token is accepted
    only from the leader's tree (peer pinning, start time). The worker `--settings` come from code,
    with `--setting-sources=` and `--strict-mcp-config`, and acceptEdits stays inside the worktree.
    A worker cannot reach the main `.vr-team/` board or a leader tool.
  - *Board fields as argv or paths.* The IDs, `CrateName` and `Model` are validated by pattern.
    The worktree is checked against `<repo>/.claude/worktrees/<id>` with canonicalize. Files globs
    reach vr-git-write only as matched, validated paths. `run_heavy` parameters go through
    `valid_param`. None reaches a shell.
  - *Display text through safe_text.* Covered for:
    - `orch_notices`;
    - `ask_notice`;
    - the board cells;
    - the agent feed (`display_line` calls `sanitize`);
    - the import errors;
    - the answer prompt.
  - *Git writes.* Every git write is in vr-git-write: `commit_files`, `merge_*`, `ff_only`,
    `worktree_*` and `branch_delete` are called only from lifecycle and merge. The other git
    commands are reads: `check-ignore` and `rev-parse` (runtime cleanup), `rev-parse` (heavy, L5),
    `ls-files` (P1 team_manifest), plus tests.
- **ACs against production paths.**
  - AC-O1: Import Board command plus import on a tool open.
  - AC-O2: `try_reload` / `sync_locked` (markdown wins).
  - AC-O3: `next_ready` through `sched`.
  - AC-O4: `merge_task`, gates, `ff_only` and cleanup (`cleanup_worktree` is called from
    `merge.rs:831`).
  - AC-O5: handle and status are OK; the row is not marked stalled (M2).
  - AC-O6: `spawn_agent`, `report_done` and `agent_status`.
  - AC-O7: AccountsLoop, `resume_agent` and `park_row`.
  - AC-O8: Board / Agent tabs, ask line, notice and answer.
  - AC-O9: `capture_view` / `restore_view`. The runtime tick comes before `team_start::poll` in the
    same pass, so a restored leader gets its grant.
  - AC-O10: prose path, with no env or config.
  - AC-O11: see the remote check below.
  - AC-O12: viewer, prose notice, reconcile once per lock, viewer takeover.

  I scripted a sweep for pub fns with no non-test caller. It found only test helpers and accessors
  (`set_team_accounts`, `team_accounts`, `has_workers`, `live_agents`, `set_pid`, `proc_stamp`,
  `read_mark`, `close_input`, `for_started`, `has_column`). No AC depends on them.
- **Remote refusal.**
  - `Runtime::step` stops the runtime for a remote window.
  - `leader_grant` returns `Prose::Off`.
  - `remote::spawn` refuses a team spawn.
  - The place table covers `team.board`, `team.agent`, `team.import_board` and `team.answer`, and
    `import_board` checks again.
  - `board_tab::show` and `poll` close the view.
  - `capture_view` and `restore_view` do nothing in a remote window.
- **Leaks and holds.**
  - Bounded: agents (64 finished), runs (256), notices (drained each tick), reservations (Drop),
    the merge slot (`guarded` catches panics), `LiveGuard`, worker tokens (revoked on exit), the
    `overdue` map (entries only on timeout).
  - Account holds are released only at the next switch (`release`). This is bounded by the number
    of accounts and is intended.
  - Unbounded: the leader question (M1), run files and logs (L2).
  - Rows left `in progress` by a dead worker: by design they wait for the leader, and reconcile
    pauses rows with a stale pid stamp at the next start. The stalled case is M2.
- **Tests.** None run (read-only pass; a QC agent was running live checks). No target dir was
  created.

## P2-18 re-check

I reviewed `git diff master...team/p2-18` (merge 2cbd435, 14 files) and 04_dev_P2-18.md by reading
only. I ran no tests; the dev reports the lib green twice.

### Verdict: APPROVED_WITH_NITS

M1–M3 and L1–L5 are fixed. QC riders D1, D2 and D4 are handled. Three Low nits remain (N1–N3 below);
none blocks.

### Findings re-checked
- **M1, fixed.**
  - `CallCtx.session` carries the grant key, and `session_key(ctx)` returns `leader:<grant>`, so
    each leader run has its own question slot, budget and answers.
  - `ServerConfig::on_end` is called on `revoke` (which is how `team_start::retire` ends a session)
    and on `reap_dead_leaders`, which runs every BOARDS_EVERY in `tick`. It reaches
    `AskBook::drop_session`.
  - `drop_session` wakes a waiting `check`. Expired `recent` budgets are pruned.
  - The UI label stays `leader` (`asker_label`). The answer is still bound to the question id.
  - Heavy-run ownership moves to the per-grant key with no loss: the leader still sees every run
    (`tools.rs` heavy_status filter).
- **M2, fixed.**
  - `Status::Stalled` exists (keyword `stalled`).
  - `pump` calls `mark_stalled` when `exit.stalled`, before `forget_worker` and the Ended event. It
    marks only rows in a live status (in progress, running, review, qc, fix), with one notice.
  - Round-trip: the status cell is free text parsed by keyword and rendered verbatim, so
    `stalled (… ; vr-ide stopped it)` re-imports as `Stalled`. The text holds no pipe or newline.
  - Scheduler:
    - not counted as running (`running_of` counts only in progress, running and merging), so its
      files are freed;
    - not offered as ready (`sched` priority is None, as for blocked);
    - `startable` accepts it, so it can be resumed;
    - `SETTABLE` does not include it: only vr-ide sets it.
  - The guard parses no status, and the Board tab shows it red with an i18n label.
- **M3: retire plus notice accepted.**
  - I agree with the dev's reasoning. The bridge does not reconnect, and claude does not respawn a
    stdio server that exited, so re-binding the old token would give the leader nothing.
  - Retiring removes the config file. The leader keeps the native env, so the guard still denies
    board edits, and the new runtime already owns the JSON. That is the safe direction.
  - The notice asks the user to end that leader and press Enter, and the restart gets a fresh
    grant (tested).
  - The serial check fires only on a change from a known runtime: not on first start, and not for
    prose leaders after a viewer takes over (they have no grant).
- **L1, fixed.**
  - `OrchestratorLock::release()` runs in `Orchestrator::drop` after the server and before
    `dog.shutdown`.
  - Owner stores re-check `held()` under the workspace flock in `lock()` and `try_reload`
    (`StoreError::Released`). An old call thread therefore writes nothing once the next runtime
    can own the board, and a merge gate killed by shutdown leaves the row `merging`, not `fix`.
  - Rows of workers killed at stop keep their pid stamp, so the next runtime's reconcile pauses
    them.
- **L2 / D4, fixed and safe.**
  - `sweep_run_dir` runs after `McpServer::start`, so the dir is already 0700 and owner-checked.
  - Each entry is read with `symlink_metadata` (never followed) and must be owned by our euid and
    be a regular file or a socket. A symlink with a dead owner's name stays (tested).
  - Files are removed only when the owner pid is not ours and `kill(pid, 0)` gives ESRCH. A
    reused pid is kept, which is the safe direction. Sockets go only through `clear_stale` (one
    that does not answer).
  - The older `worker-<uuid>` name goes only after DEFAULT_WALL + 1 h. A pid is at most 7 digits
    and the uuid head is 8 hex characters, so the two names cannot be confused.
  - A live vr-ide's files are never removed.
  - `Orchestrator::drop` waits up to 1 s for the supervisors to unlink. Logs are pruned every
    5 min.
- **L3, fixed.** `tree_slot` counts a leader tree against its own grant key (the smallest one when
  nested). Tested.
- **L4, fixed.**
  - The merge job has its own runner (`merge_git`, 600 s per write, not capped).
  - start_task and commit_task keep 40 s. Timeouts say that hooks are included (`hook_budget`), and
    the tool description says so too.
- **L5, fixed.** `local_md` uses `git_in` (outer GIT_* removed, fsmonitor and hooks off) and
  `output_within` (2 s, then the child is killed).
- **D1, done.**
  - `import_new_markdown` runs for the owner only.
  - It imports a markdown board with no JSON through `BoardStore::open`, which applies the store's
    no-row-in-progress rule.
  - A refusal gives one notice per board, and the board is retried only when its markdown stamp
    changes.
  - A viewer imports nothing.
- **D2, done.**
  - The Board tab lists boards on every read (`board_features`: names only, nothing followed). It
    opens main, else the first board, and ←/→ step through several.
  - The tools default to main, or to the only board when main is absent. With two or more boards
    and no main, the tools still default to `main` and refuse, while the Board tab shows the first
    board. That is acceptable: the tools do not guess.
- **Worker run-file rename.** The only producer of names is `run_file_names`
  (`worker-<pid>-<session>.*`). The only readers are the sweep and the tests. Nothing reads the old
  name.

### Nits (Low, none blocking)
- **N1.** `mcp.rs:655` `end_where` evaluates `which` twice, once in `filter` and once in `retain`.
  For `reap_dead_leaders` the predicate reads /proc, so a leader that dies between the two passes is
  removed by `retain` without being in `ended`. Its connections are then not shut down and
  `on_end` is not called, so that leader's question stays open (the M1 symptom, in a tiny window).
  Fix: retain by the collected keys (`!ended.iter().any(|(k, _)| *k == g.key)`).
- **N2.** A stalled row that is resumed keeps the status `stalled`. `spawn_agent` on a row that
  already has a worktree does not change the status, and the worktree usually has changes, so
  `start_task`'s adopt check refuses it. While the new worker runs, the row is not counted in
  `running_of`, so overlapping files can be scheduled. `report_done` then moves the row to review
  only from in progress or fix, so the row stays `stalled`. Paused and blocked rows already behave
  this way on master. Suggestions:
  - `spawn_agent` for a developer sets the row to `in progress` when its status is stalled,
    paused or blocked;
  - or the skill tells the leader to call `board_set_status in progress` first. Today the skill
    never mentions `stalled`.
- **N3.** D1 changes the AC-O10 surface a little. A prose leader's board (no JSON yet, nothing in
  progress, e.g. at plan time) in the orchestrator's repo is now imported and re-rendered by
  vr-ide without any tool call or command. Edits are not lost (render is compare-and-swap, and the
  markdown wins), but the prose leader's next Edit may meet a file that changed under it. A board
  that has gone through this keeps working unchanged in an older vr-ide that does not know
  `stalled`: such a row reads as an unknown status. Record this as accepted in decisions.md, or
  limit auto-import to repos where a native grant was issued.
