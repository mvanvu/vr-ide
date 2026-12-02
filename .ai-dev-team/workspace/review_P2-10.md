# Review P2-10 — vr-team skill / rule / guard text for the native tools

Reviewer: dev-team reviewer (read-only). Branch `team/p2-10` (`0be7dc3`, master merged), `git diff master...HEAD`.

## Verdict: CHANGES_REQUESTED

2 major, 2 medium, 2 low, 2 minor.

## What holds
- The 18 tool names match `Kind::name` in `crates/vr-ide/src/orch/tools.rs` exactly (16 leader tools in the table, `report_done` / `ask_leader` / `run_heavy` / `heavy_status` named for workers). Arguments match `Kind::spec`: required fields, `board_add_task` status enum (queued / waiting / blocked / paused), `done` not in `SETTABLE`, `argv` leader-only, `wait_agents` `timeout_ms` capped at 50 s, `report_verdict` commit 12+ hex, `merge_task` the only way to `done`.
- Guard rule: `native_board_denied` returns False unless `os.environ['AI_DEV_TEAM_NATIVE'] == '1'`, and it only denies. It adds no allow path, so the T10 allowlist stays as it was. Without the env it runs no code that has side effects, so placing it before the run-root return changes nothing for non-native sessions. Because it sits before `guard_off`, `leader_guard: off` does not switch it off either.
- Env trust: the hook inherits the claude process env. A session's `export` / `unset` in Bash never reaches it. Faking `=1` only adds denials. vr-ide sets it only for a granted team leader (`ai/mod.rs` 1092) and strips it from every other spawn. The leader cannot write `.claude/settings*.json` (an `env` key there is the only other lever; SEC-T13). An agent can, but the same write could set `disableAllHooks`, so this class is already open and P2-10 does not add to it. Relying on the env is acceptable under the threat model.
- `python3 assets/team/check-team.py assets/team/vr-team` → `ok: 40 files, 21 rule packs`.
- Section 18 is real: with the `native_board_denied` call removed from `main` (scratch copy), check-team reports 16 problems.
- Text for the prose path (ScheduleWakeup, AskUserQuestion, `$TEAM_BIN/run-heavy.sh`) is unchanged. `hook_run` drops an inherited `AI_DEV_TEAM_NATIVE`, so the cases do not depend on the caller's environment.

## Findings

1. **[major] A native leader cannot create a board: the SKILL's step is denied and no tool replaces it.** Phase 2 step 4 tells the leader to write `$TEAM_WS/02_tasks.md`, and a new feature needs `02_tasks-<feature>.md`. In native mode the guard denies any Write of `.vr-team/workspace/02_tasks*.md`, even when the file does not exist yet. No tool creates a board: every board tool returns `StoreError::NoBoard` ("no board yet", `store.rs` 537/546) until a markdown board exists to import (AC-O1). `BoardStore::create` has no caller outside tests. The new SKILL section does not say how a board comes into being, so a native run on a new plan dead-ends at the plan gate, and the SKILL tells the leader to do something the guard denies. Fix (text and guard, in scope): deny only once vr-ide owns the board, i.e. `board-<feature>.json` exists next to it, or the target already exists. Also say in the SKILL that the leader writes the initial board markdown once in the prose format, and the tools own it from the first tool call on. Add a check-team case for "native: Write of a new board, no json yet → allowed".

2. **[major] Board-level notes have no native path.** The SKILL keeps several leader-written lines in the board notes, after the table: the `presence:` line (edited in place, USER-9), `fable-policy:`, the Phase 0 `phase0:` checklist line, the recorded `TEAM_BIN` / content hash (Phase 0 steps 3–4), reasons for model deviations, and `unverified` rule IDs. In native mode these edits are denied and no tool writes board notes. The new text ("Board notes the prose path writes by hand go in the `note` of `board_set_status`") covers only per-row notes (200 chars, tied to a status change). It cannot hold the run-level `presence:` / `fable-policy:` lines, and it cannot edit them in place. Fix: name a native home for those lines (for example a `$TEAM_WS/run-notes.md` the guard leaves writable, which resume and the checkpoint read), or add a board-notes tool (Rust, a follow-up). Then point the `presence:` / `fable-policy:` / `phase0:` / TEAM_BIN text at it in native mode.

3. **[medium] "Native mode = env and tools listed" does not match what the guard tests (env alone).** The SKILL says that with the env at `1` but the `mcp__vr-ide-team__*` tools not listed (MCP server failed to start or crashed, tools denied), "this section does not apply and the prose path … stays exactly as written". The prose path edits the board markdown, which the guard still denies. Fix: in the SKILL, `AI_DEV_TEAM_NATIVE=1` without the tools means stop and tell the user (restart the team from vr-ide, or start a plain session for the prose path). Never fall back to prose board edits under that env.

4. **[medium] The note "every session incl. agents" is true only for the leader's in-process subagents.** vr-ide's headless workers (spawn_agent, `worker.rs` `child_env`) start from vr-ide's own environment, which never holds `AI_DEV_TEAM_NATIVE` (only the granted leader spawn gets it). So the native board rule never fires for a worker. Today the damage is limited: `acceptEdits` with `--permission-prompts none` keeps a worker in its worktree, and `commit_task` / `merge_task` keep to the Files globs. Still, a worker can hand-edit the worktree copy of the board, or reach the main copy through any Bash form its settings allow. Route to P2-10b / P2-0b: put `AI_DEV_TEAM_NATIVE=1` in the worker env, and correct the developer note and docstring wording until then.

5. **[low] Fail-open moved ahead of T10 in native mode.** `_native_board_path` calls `os.path.realpath`, which raises `ValueError` on an embedded NUL (checked: a Bash target `/x\0y`, or an Edit `file_path` with `\0`). `main` swallows the exception and allows the call. With the env set, that now happens before every later check, including the leader's T10 allowlist. It is not exploitable as far as I can see: a NUL in the Bash command or in the Edit path fails in claude itself. But it is a new fail-open point placed ahead of the allowlist. Fix: catch `ValueError` / `OSError` in `native_board_denied` and deny (or skip the realpath).

6. **[low] Bash forms not covered.** `$TEAM_STATE/workspace/02_tasks.md` (the SKILL's own variable), `cd .vr-team/workspace && echo x > 02_tasks.md`, and `rm` / `mv` with the board as the source are not caught. The first two are cheap to add (treat `$TEAM_STATE/workspace` / `${TEAM_STATE}/workspace` like `$TEAM_WS`, and resolve against a leading `cd`). The rest is the documented `bash_write_targets` limit. The store re-imports a markdown that diverges (AC-O2), so a miss leads to a re-import, not lost data.

7. **[minor]** SKILL table, `ask_user`: `check` takes the open question's id (`ask-<n>`, as the result returns it), not its "handle". The word "handle" is used for workers and heavy runs and invites a mix-up.

8. **[minor]** check-team section 18: if the `Kind::… => "name",` regex ever matches nothing (tools.rs reformatted), the cross-check passes silently (`if names and …`). Report a problem when `TOOLS_RS` exists but no names are found. The guard docstring could also say that `leader_guard: off` does not switch off the native rule (that is intended, but not written down).

## Commands run
- `python3 assets/team/check-team.py assets/team/vr-team` (worktree) → ok.
- Scratch copy with the `native_board_denied` call removed → 16 problems (section 18 bites).
- Direct guard probes with `AI_DEV_TEAM_NATIVE=1` (quoted `"$TEAM_WS"`, `~`, `sed -i` relative → denied; `$TEAM_STATE`, cd-then-write, rm, mv source → allowed; NUL → exception, fail-open).
- cargo `team_content` not re-run (the developer's run: 3 passed).

## Round 1

Commit `1773bdc` on `team/p2-10`. Notes: 04_dev_P2-10.md, section "Round 1".

### Verdict: CHANGES_REQUESTED

1 major (new, a regression), 1 medium (new), 2 low. All round-0 findings are resolved except #4: the fix for it opened R1-1.

### Round-0 findings
- #1 (first board) **fixed.** `_native_board_create` lets a Write through only when the `02_tasks(-<f>)?.md` does not exist (`lexists`, so a dangling link counts as existing) and there is no `board-<f|main>.json`. An Edit is never allowed. The SKILL's "The first board" paragraph names the import trigger correctly (`BoardStore::open` → `sync_locked`, `store.rs`).
- #2 (run notes) **fixed.** `$TEAM_WS/notes-<feature>.md` is named at every run-level line (presence, fable-policy, phase0, TEAM_BIN, eta, watchdog, verdict-gate lines), and in rule-packs and team-paths. `notes-*.md` matches neither `02_tasks*.md` nor `board-*.json`, and a feature name (`[A-Za-z0-9-]`) cannot make it one. Probe: Write of `notes-main.md` → allowed.
- #3 (env without tools) **fixed.** The leader stops and tells the user. There is no prose fallback under the env.
- #4 (workers) **resolved by narrowing the rule, which opens R1-1.**
- #5 (fail-open) **fixed.** `ValueError` / `OSError` / `TypeError` inside the rule → deny. The NUL case is covered by check-team.
- #6 **fixed** for `$TEAM_STATE/workspace/…` and a leading `cd <dir> &&|;`. rm / mv source stay the documented limit.
- #7, #8 **fixed.**

### Create path (the new allow), probed directly with `AI_DEV_TEAM_NATIVE=1`
- No overwrite found. Write over an existing md → denied. Through a directory link (`lnk/02_tasks.md` → the real workspace) → denied (`lexists` follows the intermediate link). A `..` path → denied. A link named `02_tasks-alias.md` that points at the board → denied. A new md whose `board-<f>.json` exists → denied. Edit of a missing md → denied.
- No race found. vr-ide writes a markdown only after it holds a `board-*.json`, and creates that json only by importing an existing markdown. So there is no moment where the markdown is absent while vr-ide owns the board. Two parallel leader Writes of a new board in one message could both pass, but no vr-ide state exists yet at that point, so nothing is lost.
- Leader-only: the allowance is reached only without `agent_id`. The deny itself is now leader-only too (R1-1).

### New findings

R1-1. **[major] Agents are no longer judged by the native rule, so a hand edit that the store imports can bypass the gates.** `native_board_denied` now returns False for any call with `agent_id`, on the reasoning that "the env is the leader's". That is not true for the leader's in-process subagents (Agent tool): they run inside the leader's claude process, and their hooks get `AI_DEV_TEAM_NATIVE=1`. Round 0 denied them, and round 1 lets them Edit / Write the main `02_tasks*.md` (it is a team file, so T10 allows agents). Under AC-O2 a markdown that diverges is **re-imported with its statuses** (`store.rs` `diverged_locked` → `reimport`: the markdown wins). So an agent can set its own row, or a dependency, to `done` without `merge_task`'s gates. Or it can make the markdown unparseable, and every board tool then waits ("board changes wait until it is fixed"), while the leader is denied the Edit that would fix it. That is a deadlock only the user can clear. check-team section 18 now asserts these agent cases are *allowed*.
Fix: judge every session again. Keep the `agent_id` test only on the create allowance (create stays leader-only), and restore the agent "denied" cases. Note for P2-10b / P2-0b: once headless workers get the env, a worker main thread has no `agent_id`, so the P2-12a rider must count it as a worker before this create allowance applies.

R1-2. **[medium] The leader cannot recover a first board that failed to import.** The SKILL says an unparseable markdown "is refused and kept" (with a row in progress, the user must run "Team: Import Board"). But once the md exists and no json does, the leader is denied both Edit and Write of it, so it cannot fix its own typo, and the SKILL gives no next step. Fix: allow leader Edit / Write of a board markdown while no `board-<feature>.json` exists. vr-ide owns nothing until then, so this is the prose state and opens no new route into vr-ide's store. Or have the SKILL say: tell the user, who fixes the file or imports it. The guard change is simpler and also covers a fresh checkout, where the json is gitignored and absent.

R1-3. **[low] Case folding on macOS.** The name tests use `fnmatchcase` / a case-sensitive regex, and vr-ide builds for macOS (`target_os = "macos"` in `cli.rs` and `ai/login.rs`). On a case-insensitive APFS volume, a leader Write or Edit of `.vr-team/workspace/02_Tasks.md` is not judged native. T10 then allows it as a team file, so it overwrites the board. The same applies to round 0's deny. Fix: compare the names after `.lower()`, both in `_native_board_path` and in the create test (the create test still needs the exact-case name for the json lookup).

R1-4. **[low]** `LEADING_CD` takes the `cd` argument verbatim, so `cd "$TEAM_WS" && … > 02_tasks.md` (quoted) is not resolved. Leader Bash with a redirect is denied by T10 anyway, so this only matters for agents once R1-1 is fixed. Strip the quotes as `bash_write_targets` does.

### Commands run
- `python3 assets/team/check-team.py assets/team/vr-team` (worktree, `1773bdc`) → `ok: 40 files, 21 rule packs`.
- Direct `native_board_denied` probes in the scratchpad (results above).

## Round 2

Commit `1e6270a` on `team/p2-10`. Notes: 04_dev_P2-10.md, section "Round 2".

### Verdict: APPROVED, with 2 low follow-ups

### Round-1 findings
- R1-1 **closed.** `native_board_denied` judges every call again. The allowance (`_native_board_unowned`) returns False when `agent_id` is set. Probe: agent Write of a new board → denied. check-team asserts the agent cases are denied again.
- R1-2 **closed.** While no `board-<feature>.json` exists, the leader may Write / Edit the board markdown (probe: Edit of an unowned md → allowed), so a first import refused as unparseable can be fixed. Once the json exists, the SKILL says to ask the user, which is the right limit without a store marker.
- R1-3 **closed.** Names are case folded, and the json lookup is a case-folded `listdir`. Probes: `02_Tasks.md` → denied; a `BOARD-Main.json` beside the md hides nothing (Edit denied).
- R1-4 **closed.** `cd "…" && … > 02_tasks.md` → denied.
- `python3 assets/team/check-team.py assets/team/vr-team` (worktree) → `ok: 40 files, 21 rule packs`.

### Abusing "no JSON beside it" (asked by the coordinator)
- **The leader itself, under T10:** it cannot remove or rename the json. Its Bash `rm` is limited to the session scratch dir and ignored build dirs (`_path_ok` kind `rm`). `mv` is not on the allowlist. An Edit / Write of `board-*.json` is denied by the native rule. So the leader cannot open the allowance alone.
- **Gap A, an agent:** the native rule's Bash path reads only write *destinations* (`bash_write_targets`). Probes: agent `rm .vr-team/workspace/board-main.json` and `mv <ws>/board-main.json /tmp/z` → not denied by the native rule. After that, the leader allowance applies to the markdown again.
- **Gap B, the leader without T10:** T10 is active only when `find_root` finds `.vr-team/workspace/02_tasks.md`. A native run with only `02_tasks-<feature>.md` has no T10 at all, so its leader Bash is unrestricted and can `rm` the json too. This T10 gap predates P2-10, but it is where the allowance becomes reachable.
- **Impact if the json is removed:** limited to board integrity. The next board tool call re-imports the markdown (refused while a row is in progress, until "Team: Import Board"). The row runtime fields (verdicts, task commit, pids) are lost. So `merge_task` needs fresh APPROVED / QC_PASS on the current commit, and master's gates are not bypassed. But a hand-written `done` in the markdown would be imported, and `next_ready` would then start dependents of a row that was never merged. That needs two steps the SKILL forbids. Gap A needs an agent to go rogue first.

### New findings (low, follow-ups; not blocking)
R2-1. **[low]** In native mode, deny `rm` / `mv` / `unlink` of a board file as the *source* (at least `board-*.json`), for every session. That closes gap A. Gap B belongs with the T10 root detection: also accept `02_tasks-*.md` in `find_root`. That is a separate task, since it changes T10 for prose runs.
R2-2. **[low]** The no-link test `os.path.realpath(target) != os.path.normpath(target)` covers the whole absolute path, including ancestors above the repo. Probe: a repo reached through a linked ancestor (`…/viahome` → `…/real`) → the first-board Write is denied. A user whose home or projects folder is a link (or macOS `/tmp` → `/private/tmp`) is back in the round-0 deadlock, with no first board. Fix: test links only from the run root down (`_no_link(top, rel)`, as T10 does), or compare against the realpath of the repo root.

## P2-10b

Commit `9811c22` on `team/p2-10b` (P2-10 merged). Notes: 04_dev_P2-10b.md.

### Verdict: APPROVED, on the condition that F1 lands before Step B ships

Findings: 1 medium (process), 1 medium (a known escape class that now gets a quieter route), 3 low.

### What holds
- `python3 assets/team/check-team.py assets/team/vr-team` (worktree) → `ok: 40 files, 21 rule packs`.
- Worker env through the real entry point: with `AI_DEV_TEAM_WORKER=1`, a Write of a board markdown that vr-ide does not own yet is **denied**. `main` injects `agent_id`, so the leader allowance is closed. The same call with only `AI_DEV_TEAM_NATIVE=1` (the leader) is allowed. A worker `Stop` → no leader turn check. `native_board_denied` runs under the worker env even without the native env.
- R2-1 (removal on the source side): agent `rm`, `mv`, `unlink $TEAM_WS/…`, `rm -rf .vr-team`, `cd .vr-team && rm workspace/board-main.json`, `command rm …` and the case variant `BOARD-main.json` → all denied.
- R2-2: a repo reached through a linked ancestor → the first-board Write is allowed. A link below the run root still denies (check-team cases).
- `find_root` now finds a run that has only `02_tasks-<feature>.md` (probe). For prose runs that is stricter (T10 now applies there), which is intended.
- Agent text: the "Headless worker (vr-ide)" sections apply only when the four worker tools are listed. They match tools.rs: `report_done` carries the notes, `ask_leader` asks one question at a time, `run_heavy` / `heavy_status` handle heavy runs. They never tell a worker to edit the board or the notes. The reviewer's `tools:` gains the four mcp tools. That is harmless in prose mode, and the leader's server lists only leader tools, so an in-process reviewer of a native leader does not enter worker mode.

### Trusting an env var for worker vs leader (asked by the coordinator)
- **Acceptable**, once vr-ide sets it the planned way: `"env": {"AI_DEV_TEAM_WORKER": "1"}` in the worker `--settings` json. That json is written by vr-ide into its private run dir, and the worker runs with `--setting-sources=` (empty), so no project, user or local settings can override it. The worker's own `export` / `unset` never reaches its hooks, and acceptEdits plus `--permission-prompts none` keep it out of the run dir. Faking the variable *on* only moves a session from leader rules to agent rules plus the native board rule. Taking it *off* is not possible for the worker.
- **Can the leader set `AI_DEV_TEAM_WORKER=1` on itself?** Not by the routes it has:
  - the process env comes from vr-ide;
  - `.claude/settings*.json` writes are denied to the leader (SEC-T13);
  - T10 denies `export` and launching claude;
  - `AI_DEV_TEAM_WORKER=1 <team script>` does pass `_assign_ok` (any `AI_DEV_TEAM_*` name with a digit value), but it reaches only that script's process, never the leader's hooks.
  
  Two gaps remain, F1 and F2 below.

### Findings
F1. **[medium, process; condition for Step B]** Until the rider lands in Rust (P2-14b / P2-0b), a headless worker's main thread has no `agent_id`, no worker env and no `AI_DEV_TEAM_NATIVE`. It is also not a `leading_run` (no dev-team Skill call in its transcript). So `main` returns before both the agent rules and the leader rules, and the native board rule does not fire: the worker is effectively unguarded. The rider must:
  - put `AI_DEV_TEAM_WORKER=1` in the worker settings `env`;
  - **strip `AI_DEV_TEAM_WORKER` from every non-worker spawn**, as `NATIVE_ENV` is stripped today (`ai/mod.rs` `env_remove`), so a value inherited from vr-ide's own environment never reaches a leader and turns it into a "worker";
  - come with a test that a spawned worker's hook sees the variable.
  
  Keep `spawn_agent` out of real runs until then.

F2. **[medium, an existing escape class, now quieter]** Agents (in-process subagents included) are not denied writes to `.claude/settings*.json`: `edit_denied` / `_settings_file` are leader-only. The native leader is started without `--setting-sources`, so it loads `<repo>/.claude/settings.local.json`. An agent that writes `{"env": {"AI_DEV_TEAM_WORKER": "1"}}` there downgrades the leader on its next start (or when settings reload): no T10 allowlist, no Stop checks, while the guard still looks active. `disableAllHooks` was already reachable this way, so this is not new, but the downgrade is now silent. Fix (small, guard only): deny `_settings_file` targets for every session, through Edit / Write and known Bash writes. Optionally, have vr-ide start the leader with its own `--settings` carrying `AI_DEV_TEAM_WORKER` unset / `AI_DEV_TEAM_NATIVE=1`. Also narrow `_assign_ok` so that `AI_DEV_TEAM_WORKER` / `AI_DEV_TEAM_NATIVE` are never accepted as leader assignments (hygiene).

F3. **[low]** Rules that read `agent_type` (`qc_write_denied`, monitor checks) see no `agent_type` on a headless worker's main thread unless claude provides one for `--agent`. The injected `agent_id` does not carry the role, so a headless qc may miss its own write limits. Confirm with a spike what the hook input holds under `--agent vr-team:qc`, or carry the role in the env (`AI_DEV_TEAM_WORKER=qc`) and derive `agent_type` from it.

F4. **[low]** Removal forms still not covered: `find … -delete`, `git clean -fdX .vr-team` (it deletes the git-ignored `board-*.json`, a plain git command), `xargs rm`, and interpreter `os.remove`. Adding `git clean` and `find -delete` is cheap. The rest is the documented parser limit.

F5. **[low]** `_native_board_source` also denies `mv .vr-team/workspace …` (the Phase 0 archive step) for every session in native mode. That is fine as long as the SKILL's archive step in native mode goes through the user or vr-ide. Say so in the SKILL, or exempt the leader's archive form when no board json is present.

## P2-10b re-check

Commit `e0e0b59` (quick pass). Notes: 04_dev_P2-10b.md, section "Quick pass". check-team in the worktree → `ok: 40 files, 21 rule packs`.

### Verdict: CHANGES_REQUESTED, on F2 only

1 medium (F2 still open: easy bypasses remain), 1 low. F3, F4 and F5 are fixed.

### Checked
- **F3 fixed.** `AI_DEV_TEAM_WORKER` takes `1` or a role. `worker_role()` accepts only `[a-z][a-z-]*` and sets `agent_type=vr-team:<role>` only when the input has none, so a real `agent_type` is never overridden. Every rule that reads `agent_type` (monitor, qc) only tightens, so no role value can loosen the guard.
- **F5 fixed.** The SKILL archive step now says: in native mode, ask the user to archive, never work around the denial.
- **F4 fixed for the named forms.** Agent + native probes through the real entry point (a repo with an active run): `git clean -fdX .vr-team/workspace`, `find .vr-team -name "board-*" -delete` and `find .vr-team/workspace -delete` are denied by the native rule. `git clean` in any form (`-C`, `-- .`, the bare form) is also denied for agents by BASE-11, and for the leader by T10.
- **F2, the forms that are covered:** Edit / Write, `echo > .claude/settings.local.json`, `cp x .claude/settings.local.json`, `~/.claude/settings.json`, and `mv .claude/settings.local.json …` are denied. The check runs before the `not active` return whenever a worker env or the native env is set.

### Bypasses found (agent + native env, real entry point, active run)
R-1. **[medium] F2 is not closed.** These are **allowed**:
  - `cp /tmp/s.json .claude/`: the destination is a folder, so the file lands as `.claude/s.json`. With the source named `settings.local.json`, it lands as `.claude/settings.local.json`.
  - `echo x > $HOME/.claude/settings.json`: targets that start with `$` are skipped.
  - `cd .claude && echo x > settings.local.json`: `settings_write_denied` does not apply `LEADING_CD`, as the native rule does.
  - `mv /tmp/dotclaude .claude`: a whole folder put in place of `.claude`.
  - `rm -rf .claude`: removes the settings file and its deny or permission entries.
  
  Any of the first four writes `{"env": {"AI_DEV_TEAM_WORKER": "1"}}` (or `disableAllHooks`) into the leader's settings, which is the escape F2 was about.
  Fix:
  - resolve a copy or move destination that is an existing folder, or ends in `/`, to `<dir>/<basename(source)>`;
  - expand `$HOME` / `${HOME}` (and `$CLAUDE_CONFIG_DIR`) before the test;
  - reuse the native rule's `LEADING_CD` resolution;
  - treat a `.claude` folder itself (or the config dir) as protected when it is the destination or the source of `mv` / `cp -r` / `rm` / `ln`.
  
  Add check-team cases for each.

R-2. **[low]** `find . -name "board-*" -delete` and `find . -path "*workspace*" -exec rm {} +` started at the repo root are allowed. The start point is not the workspace, so `_native_board_source` does not match. Treat a `find … -delete|-exec` start (and a `git clean` operand) as a board source when it is an ancestor of a `.vr-team/workspace`, i.e. `os.path.isdir(<start>/.vr-team)` or one of its parents. Lower priority: `git clean` is already denied by BASE-11 / T10, and `find -delete` only reaches agents.

Notes files: `rm .vr-team/workspace/notes-main.md` is allowed. That is consistent with the rule (notes are never judged), and the worker text forbids it. It is not a finding.

## P2-10b re-check 2

Commit `5a08a71` (quick pass 2). Probes: agent + `AI_DEV_TEAM_NATIVE=1`, real hook entry point, in a scratch repo with an active run and a worktree `.claude/worktrees/w1`, with the real `CLAUDE_CONFIG_DIR=/home/rainy/.local/state/vr-ide/accounts/mvanvu`. check-team was not re-run this round (the developer reports it ok).

### Verdict: CHANGES_REQUESTED

1 blocker (the guard now blocks normal work), 1 medium (bypasses remain), 2 low.

### Now denied (R-1 / R-2 forms and the new tricks)
- `".cl"aude/` destination; through a link `lnk/` → `.claude` (realpath); `lnk/settings.loc""al.json`.
- Climbing with `..`: `.claude/worktrees/w1/../../settings.local.json` and `.claude/worktrees/w1/../../`. From a cwd inside the worktree: `cp … ../../` and `../../settings.loc""al.json`.
- A python one-liner naming `settings.local.json`.
- `find . -name "board-*" -delete`, `find … -exec /bin/rm {} +`, `find . -exec rm -f {} \;` (native).

### Findings
RC2-1. **[blocker, over-blocking] Every absolute `$TEAM_BIN` command is now denied, for the leader and for agents.** `_bash_names_claude` denies any command whose text contains `os.path.abspath(CLAUDE_CONFIG_DIR)`, and `_claude_dir` treats anything inside the config folder as protected. In vr-ide the config folder is the account folder (`…/vr-ide/accounts/<name>`), and the plugin cache, i.e. `TEAM_BIN`, lives under it (`…/accounts/mvanvu/plugins/cache/…/references`). The SKILL requires absolute `TEAM_BIN` values in every brief, and T10 allows team scripts by absolute path. Probe: `<abs TEAM_BIN>/run-heavy.sh cargo test -p vr-ide` → **denied** (settings reason). The same breaks `rule-checks.sh`, `monitor-scan.py` and reads of transcripts under `<config>/projects`. check-team misses it because none of its cases names a path under the config folder. Fix: protect only the settings files of the config folder (`<config>/settings*.json`, and the folder itself as a `mv` / `rm` / `cp -r` operand), not every path inside it. Add check-team cases with `CLAUDE_CONFIG_DIR` set to a folder that holds a fake `plugins/cache/…/run-heavy.sh` (allowed) and a `settings.json` (denied).

RC2-2. **[medium] The fail-closed text test still has bypasses** (all allowed):
  - globs: `cp s.json .clau?e/`, `cp s.json .cl*/`, `ln -s .cl?ude foo`;
  - variables and substitution: `d=.cl; cp s.json ${d}aude/`, `cp s.json $(printf .cl)aude/`, `cp s.json $HOME/.cl""aude/` (write targets that start with `$` are skipped);
  - quoting split across `cd`: `cd ".cl"aude && cp s.json settings.loc""al.json` (the regexes run on the raw text, and the cwd is not moved by the `cd`).
  
  Fix:
  - match the segment and the settings name on the shell-unquoted words (`_line_tokens`), not on the raw text;
  - deny, in fail-closed fashion, a write or copy destination that holds a glob character or starts with `$` / holds `$(`;
  - apply the `LEADING_CD` resolution, as the native rule does.
  
  (`ln -s .cl?ude foo` followed by a write through `foo/` is caught at the write by realpath, so the link alone is harmless.)

RC2-3. **[low, over-blocking]** Any Bash command naming a project file called `settings.json` is denied, for example `cat src/settings.json` or `git diff .vscode/settings.json`. Edit / Write of those still pass, so the cost is reads and git commands on such projects. Limit `SETTINGS_NAME` to names inside a `.claude` / config path once the words are unquoted (RC2-2 makes that possible). `ls .claude/worktrees` (with no id) is denied too. That is minor (`git worktree list` is the usual form), but either allow the bare folder or say so in the reason.

RC2-4. **[low]** `find . -name "board*" -print0 | xargs -0 rm` is allowed in native mode. That is the documented pipe / xargs limit, and BASE-11 / T10 do not cover it either. Add it to the parser-limit list in the notes, or deny `xargs` + a removing program in native mode.

### Not over-blocked (checked)
In a worktree cwd: `cargo check -p vr-ide`, `git status`, `git -C <abs worktree> diff --stat`, `ls <abs worktree>/src` and `$TEAM_BIN/run-heavy.sh --status` (variable form) are allowed.

## P2-10b re-check 3

Commit `3b292db` (quick pass 3). Notes: 04_dev_P2-10b.md, section "Quick pass 3". check-team in the worktree → `ok: 40 files, 21 rule packs`. Probes: real hook entry point, scratch repo with an active run, `AI_DEV_TEAM_NATIVE=1`.

### Verdict: CHANGES_REQUESTED

1 medium: a simple bypass through the new exemption. Everything else is closed.

### Blocker RC2-1: closed
- **Leader**, with this plugin's own scripts by absolute path (`…/skills/project-profiling/references/{run-heavy.sh --status, rule-checks.sh disk …, monitor-scan.py}`): allowed. That holds both without `CLAUDE_CONFIG_DIR` and with it pointing at a folder that contains the scripts. A leader `$TEAM_BIN/…` is still denied by T10 (no `$` in leader Bash). That predates this round, and the SKILL uses absolute values.
- **Agent**, from a worktree cwd, with the installed plugin path under the real config folder (`…/accounts/mvanvu/plugins/cache/…`) and with `$TEAM_BIN/…`: run-heavy.sh, rule-checks.sh and monitor-scan.py are all allowed.

### Medium RC2-2 retries: all denied now
`.clau?e/`, `.cl*/`, `d=.cl; … ${d}aude/`, `$(printf .cl)aude/`, `$HOME/.cl""aude/`, `cd ".cl"aude && … settings.loc""al.json`.

### Exemption abuse (`$TEAM_WS|STATE|BIN|TOOLS` words)
- Denied: `TEAM_BIN=~/.claude; cp x $TEAM_BIN/settings.json`, `TEAM_BIN=.claude; cp … $TEAM_BIN/`, `export TEAM_BIN=.claude; …`, `env TEAM_BIN=.claude sh -c "cp … \$TEAM_BIN/"`. The literal `.claude` in the assignment gives each of them away.
- **RC3-1 [medium]: allowed** (agent, one line each):
  - `TEAM_BIN=.\claude; cp /tmp/a.json $TEAM_BIN/settings.loc\al.json` (also with `export`). The backslash keeps `.\claude` and `settings.loc\al.json` out of the segment and name regexes. The assignment word has no `$`, so it is not "dynamic". The destination is exempt because `TEAM_VAR_WORD` allows backslashes in its path part.
  - `TEAM_BIN=$(printf "\x2e\x63laude/\x73ettings.local.json"); cp /tmp/a.json "$TEAM_BIN"`. No word holds `cl` / `.c` / `sett` / `CLAUDE`, and the destination is exempt.
  
  Both write `<repo>/.claude/settings.local.json`, which the native leader loads: the F2 escape again. Without the exemption the same tricks are caught (`cp … .\claude/settings.loc\al.json` → denied, through write-target unescaping), so the exemption is the hole.
  Fix:
  - exempt the four variables only when the command does not set them: deny `TEAM_(WS|STATE|BIN|TOOLS)=` anywhere in the words, and `export` / `declare` / `typeset` / `local` / `read` / `env … TEAM_…=` / `printf -v` naming them;
  - drop backslashes before the `cl|\.c|sett|CLAUDE` test and before `CLAUDE_SEGMENT` / `SETTINGS_NAME`, which closes the `.\claude` spelling in general;
  - exclude `\` from `TEAM_VAR_WORD`'s path class.
  
  Since the Bash tool keeps no shell variables between calls, the session env (set by vr-ide) is then the only source of these values.

Anything beyond RC3-1 falls under the documented SEC-O9 residual (02_threat-model-p2.md, last note), and I raise nothing further.

## P2-10b re-check 4

Commit `644e8c7` (quick pass 4). Notes: 04_dev_P2-10b.md, section "Quick pass 4". check-team in the worktree → `ok: 40 files, 21 rule packs`. Probes: agent + `AI_DEV_TEAM_NATIVE=1`, real hook entry point, scratch repo with an active run.

### Verdict: CHANGES_REQUESTED

1 medium: one RC3-1 variant remains. Plus 1 low.

### RC3-1 and its variants
- Denied: `TEAM_BIN=.\claude; cp … $TEAM_BIN/settings.loc\al.json` (plain and `export`), `TEAM_BIN=$(printf "\x2e\x63laude/…")`, `declare TEAM_BIN=$(…)`, `export TEAM_BIN=<repo>/.claude/worktrees/w1/../..`.
- **RC4-1 [medium]: allowed.** `printf -v TEAM_BIN "\x2e\x63laude/\x73ettings.local.json"; cp /tmp/a.json "$TEAM_BIN"`, and `printf -v TEAM_WS %s "$(printf \x2e\x63laude)"; cp /tmp/a.json "$TEAM_WS"/`. `printf -v NAME` assigns without `NAME=`, so `TEAM_ASSIGN` never sees it, and the destination word is exempt. That writes `<repo>/.claude/settings.local.json` again. (`printf -v` was in the RC3-1 fix list.)
  Fix: in `_team_var_tampered`, deny `printf -v` (and `-v` inside a combined option) naming `TEAM_*` / `CLAUDE_CONFIG_DIR`. Also `mapfile` / `readarray` and `getopts`, which assign by name too. Simplest: deny any command that names a `TEAM_*` variable as a bare word, other than the plain literal `export` form.

### The deliberate deviation (a literal `export TEAM_BIN=<abs>`)
- `..` into `.claude` → denied (normpath).
- **Through a symlink** (`export TEAM_BIN=<repo>/lnk`, with `lnk` → `<repo>/.claude`), and with a **relative** literal from a worktree cwd (`export TEAM_BIN=../..` or `../../hooks`): allowed. A file then lands in `.claude/` (`cp /tmp/a.json $TEAM_BIN/` → allowed). Writes of a settings file name are still denied, by the name test on the source / destination words. So the deviation cannot reach `settings*.json`, but it can reach `.claude/hooks/` (`export TEAM_BIN=../../hooks; cp evil.sh $TEAM_BIN/pre.sh` → allowed).
- RC4-2 **[low]**: for the deviation, require an absolute value and test `os.path.realpath(value)` against the protected folders. This does not change the risk much, because the **Write tool is not denied on `<repo>/.claude/hooks/…`** (probe → allowed): the Edit / Write side protects only `settings*.json`. A hook script that the user's settings already reference could be overwritten either way. Extend the Edit / Write protection to `hooks/` under a `.claude` folder and under the config folder, to match the Bash side, which already protects `hooks/`.

Anything beyond RC4-1 and RC4-2 is the documented SEC-O9 residual (for example an interpreter one-liner that builds the name).

## P2-10b re-check 5

Commit `a98538f` (quick pass 5). Notes: 04_dev_P2-10b.md, section "Quick pass 5". check-team in the worktree → `ok: 40 files, 21 rule packs`. Probes: agent + `AI_DEV_TEAM_NATIVE=1`, real hook entry point, scratch repo with an active run.

### Verdict: CHANGES_REQUESTED

1 medium, a one-character fix. RC4-2 is closed.

### RC4-1 (setters)
- Denied: `printf -v TEAM_BIN …`, `mapfile -t TEAM_WS`, `read -r TEAM_BIN`, `getopts x TEAM_BIN`, `declare -n TEAM_BIN=X`, `X=TEAM_BIN; eval "$X=…"`, `for TEAM_BIN in …`. A plain literal `export TEAM_BIN=/tmp/x` is allowed, as intended.
- **RC5-1 [medium]: allowed.** `printf -vTEAM_BIN "\x2e\x63laude/\x73ettings.local.json"; cp /tmp/a.json "$TEAM_BIN"`, and `printf -vTEAM_WS "\x2e\x63laude"; cp /tmp/a.json "$TEAM_WS"/`, with the option glued to the name. In `_team_var_tampered`, the "inside a longer name" skip (`command[m.start()-1].isalnum() or == '_'`) treats the `v` of `-vTEAM_BIN` as part of an identifier, and the destination stays exempt. That writes `<repo>/.claude/settings.local.json`.
  Fix: scan back to the start of the run of `[A-Za-z0-9_]` and skip only when it forms a real identifier: a letter or `_` first, not preceded by `-`. Otherwise deny. Simpler still: deny any word that matches `-\w*TEAM_` / `-\w*CLAUDE_CONFIG_DIR`. Add a check-team case for `printf -vTEAM_BIN x`.

### RC4-2 (hooks): closed
Write tool and Bash `cp`, agent: `.claude/hooks/pre.sh`, `lnkh/pre.sh` (a link to hooks), `lnk/hooks/pre.sh` (a link to `.claude`), `<worktree>/../../hooks/pre.sh` and `~/.claude/hooks/x.sh` are all denied. The same holds through `export TEAM_BIN=<link to hooks>` and `export TEAM_BIN=../../hooks` from a worktree cwd.

### Not over-blocked
In a worktree: a Write to `src/a.rs`, `cargo check -p vr-ide` and `$TEAM_BIN/run-heavy.sh --status` are allowed.

Residual (SEC-O9): an interpreter one-liner that builds the path or name is out of scope, as documented.
