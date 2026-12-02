# Review P2-12b — stream-json parser, agent tools, report_done

Reviewer: dev-team reviewer (read-only). Branch team/p2-12b @ 16b7c2a (master 85f7430 merged in, master is an ancestor of HEAD).
Scope read: `git diff master...HEAD` (orch/stream.rs, orch/tools.rs agent section + tool table, orch/store.rs append_team_file, testdata/streams/**), plus the P2-12a pieces they rely on (worker.rs read_lines, send, user_message, the spawn argv, the declares_agent pre-check).

## Verdict: APPROVED (no blocker, no high; 3 low, 4 info)

Tests (merge check on HEAD 16b7c2a, which includes master 85f7430): `run-heavy.sh cargo test -p vr-ide --lib -- orch:: place_audit` with CARGO_TARGET_DIR=<wt>/target-rev gave `test result: ok. 249 passed; 0 failed; 4 ignored` (rc=0, 49.9 s). target-rev was deleted afterwards and the worktree is clean.

## What holds (checked)
- Parser robustness:
  - The supervisor (worker.rs read_lines) caps a line at MAX_LINE + 1 bytes while it reads and drops longer lines whole. It decodes lossily (invalid UTF-8 becomes U+FFFD). parse_line checks the length again before it parses.
  - serde_json's recursion limit of 128 turns deep nesting into an Invalid event, not a panic.
  - A line that is not an object, has no type or has a non-string type becomes Invalid. Wrong field types read as empty. Text is clipped on a char boundary and lists to 256 items.
  - System/Unknown events are kept opaque, and Tracker never stores their `data`. The unit test feeds arbitrary bytes and deep nesting.
- Stream text as data:
  - `Event::summary()` passes `display_line` (safe_text::sanitize, at most 200 chars). agent_status shows result.text and stderr only through `display_text`, and limit kind and subtype through `display_line`.
  - The board gets only the fixed text `blocked (worker refused: …)`. The question and summary pass through `plain`.
  - tool_use input is JSON-encoded before it is summarised, so ESC becomes `\u001b`. The hostile fixture covers ESC/CSI/OSC 52/C1/BIDI/CR/NUL in text, tool name, tool result, subtype, kind and result.
- Agent check (rider review_P2-12a F1b):
  - `check_agent` (stream.rs:537) accepts the run only when the named `agent` equals `vr-team:<role>`, or, when no agent is named, when `vr-team:<role>` is in `agents`. When the role is missing from the list, the run is refused, the worker is killed with no grace and the row is blocked.
  - Output before init is refused. A later init cannot clear a mismatch, because `mismatch` is set once and only on failure.
  - A worker cannot spoof init: only claude writes stdout. Tool, hook and MCP output reaches the stream only inside JSON strings, `--strict-mcp-config` is set and `--setting-sources=` is empty.
  - Is "in the list" enough? Yes, for 2.1.332. I checked the bundle (read-only `strings`): project `.claude/agents` load only when `nn("projectSettings")` holds. `--setting-sources=` turns that off, so a worktree cannot plant a same-named agent. The plugin copy is verified and declares the agent before spawn (worker.rs:960). See F5 for what this depends on.
- Limits:
  - Structured: `rate_limit_event` with status `rejected`.
  - Fallback: an assistant event with `error: rate_limit` plus the limits.rs text, or an error result plus the limits.rs text.
  - Model text, a successful result and an allowed/allowed_warning event never count (spoofed_limit fixture).
  - The first limit only becomes one AgentEvent::Limit carrying the session id.
- agent_send:
  - The text becomes one `{"type":"user",…}` line via serde (`worker::user_message`). Newlines and quotes are escaped, so a message cannot add JSON lines.
  - It is written only to the stdin of the handle's own worker. Its size is capped by the schema (16 KiB) and by `send` (MAX_MESSAGE). Ended handles are refused.
- wait_agents is bounded by `min(cfg.wait, 50 s)`. cfg.wait is already capped at CALL_LIMIT − 5 s = 45 s in ToolEnv::new.
  - A condvar wakes it. `finished` is checked under the generation lock, and the pump sets `exit` before `bump`, so no wakeup is lost.
  - At most 16 handles are taken, each pattern-checked, and an empty list is refused in check_patterns.
- Roles:
  - spawn_agent, agent_status, agent_send and wait_agents fall to `_ => Leader`. report_done and ask_leader are Worker only.
  - `allowed` is checked again in `call`. The socket test lists the tools per role and calls each leader tool as a worker.
  - report_done takes task_id and agent from the bound `Role::Worker`, never from args. Its notes go to the name fixed by `notes_name(agent, task_id)`, and task_id is a validated ID.
- append_team_file (store.rs:1230): the name may not contain `/` or start with `.`. It opens `.vr-team/` and `workspace/` without following links, reads the old file without following a link (a planted symlink is refused, which the test checks), enforces the 8 MiB cap, and writes an O_EXCL temp file that `renameat` moves into place. It never leaves the team folder.
- Locks: state→run (insert/prune) is the only nested order. No path takes run and then state. Run and worker are never held together. The pump holds the worker lock at most 50 ms per poll.

## Findings

1. **Low — agent_send can race the auto-close of stdin** (tools.rs:2382-2390 vs 2431-2437). The pump lowers `outstanding` to 0 and decides to close under the `run` lock, but calls `close_input()` later under the `worker` lock. An agent_send in between raises `outstanding` to 1 and then finds stdin closed, so the leader gets "not sent: the worker's input is closed" while the agent still shows as running. Its brief turn just ended and it is about to exit. The leader cannot get another turn into that session; it has to spawn again. The message is not lost silently, but the refusal is spurious.
   Fix: take the decision and the close under the worker lock, and have agent_send check-and-increment under that same lock. Or report `state: ending` / refuse with a clear "the worker is finishing its last turn" once outstanding reaches 0.

2. **Low — spawn_agent's concurrency check is incomplete and not atomic** (tools.rs:2245-2255, 2306).
   - The check refuses only the same task + same role. A reviewer or qc can be spawned while the developer of the same task is still live in the same worktree, so it reviews a moving tree.
   - The check and the insert are not under one lock, so two concurrent spawn_agent calls for the same task and role can both start (the MCP server serves calls concurrently).
   - The row status is not checked either: a developer can be spawned on a `review` or `done` row.
   Fix: hold one spawn mutex from the check through `agents.insert`. Refuse a verifier while a developer of the task is live. Optionally require the row status to fit the role (developer: queued / in progress / fix; reviewer/qc: review / qc).

3. **Low — report_done falls back to the default board** (tools.rs:2513-2515). When the caller's session has no live AgentBook entry, the developer's status move goes to `cfg.feature`, and so can move a same-ID row on a different board. This happens for a worker resumed by a later vr-ide or by P2-14, which never passed through this server's spawn_agent.
   Fix: carry the board in `Role::Worker` (bound at spawn), or skip the status move and say so in the reply when no entry is found. Also scope the notes file name by board, or accept the shared name and document it.

4. **Info — the cap constant does not match its doc** (tools.rs:1928, schema at the WaitAgents spec). `MAX_AGENT_WAIT` = 50 s equals `CALL_LIMIT`, yet the doc says "below". The schema allows 50000 ms, while the real cap is 45 s (cfg.wait). Calls stay bounded.
   Fix: define it as `CALL_LIMIT - 5 s`, or say in the description that waits are clipped to the server's wait.

5. **Info — what the agent check depends on** (stream.rs:537, worker.rs argv). The check is sound only while workers run with `--setting-sources=` and `--plugin-dir <verified copy>`. If projectSettings were re-enabled, a developer could leave `.claude/agents/x.md` with `name: vr-team:reviewer` in the worktree. A reviewer spawned there would pass the check and run the planted prompt, because project agents shadow plugin agents.
   Fix: add a comment at `check_agent` that links it to those flags. The worker.rs argv test already pins them; keep that test. Managed-policy agents still load, but managed settings are out of the threat model.

6. **Info — append_team_file can lose an append** (store.rs:1230). It reads, modifies and writes without a lock, so two concurrent appends to one file can drop one. That needs the same task + role reporting at once, which is only reachable through F2's race (or one ID on two boards).
   Fix: take the team-file lock, or open with O_APPEND (no-follow) instead of read + rename.

7. **Info / note for P2-13**:
   - Only `Event::summary()`, `display_line`, `display_text` and agent_status output are display-safe.
   - `Block::Text/Thinking/ToolUse.name/ToolResult.text`, `Outcome.result`, and the opaque `data` of System/Unknown events are raw stream text.
   - The Agent tab must render them through `display_line` / `display_text` or `safe_text`, never raw, including the tool_use `input` JSON and the `cwd` / `model` fields of init.

## Process
- No real claude was started. ~/.local/state/vr-ide and pid 3409833 were not touched. Only the claude bundle under ~/.local/share was read (strings) to check how agents load.
- Nothing staged, committed or edited in the worktree. target-rev was deleted after the run.
