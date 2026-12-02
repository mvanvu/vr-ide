# Review P2-9 — leader launch wiring

Reviewer: dev-team reviewer (read-only). Branch team/p2-9 @ 108806c (master ec7341b merged), worktree .claude/worktrees/p2-9.
Scope: `git diff master...HEAD` — ai/{team_start,team_native_tests,spawn,switch,mod,usage}.rs, orch/runtime.rs, i18n en/vi.

## Verdict

APPROVED — 0 blocker, 0 high, 0 medium, 3 low, 4 info. The low findings can go in a follow-up or be fixed now (each is a few lines).

## Checked and fine

- Token never in argv: argv carries only `--mcp-config <path>`; the token sits only in the config's `mcpServers.vr-ide-team.env` (VR_IDE_TEAM_TOKEN). The leader's own env has no token (tested). `Grant` Debug is redacted, `Token` Debug prints `Token(..)`. Notices take `sanitize(e)` of error text that never holds the token (issue error, path + errno). Nothing in tracing.
- session.rs: `AiSession.team_grant` is memory only; `capture` is not changed; the restore test checks TOML and JSON for token, `.leader-`, `mcp`, run dir.
- Config file: in the run dir that `mcp::check_run_dir` checked (0700, owner = euid), dir opened O_DIRECTORY|O_NOFOLLOW, file openat O_CREAT|O_EXCL|O_NOFOLLOW 0600 + fchmod (umask-independent), unlinked on write error; a failed write revokes the token. Name `<pid>.leader-<n>.json` is unique per process; the EXIST path only covers a dead earlier process with the same pid.
- Delete-old race: the old config/token are retired only in `restart_in` (refuses while `s.running()`), `switch::run` (the old run has exited before the switch spawns) and `close`. A running leader never loses its config. claude reads `--mcp-config` at start; revoke also shuts open bridge connections.
- Revoke timing: each start goes through `start_program` → `leader_grant` → new `issue(Role::Leader)`; the old grant is swapped out and revoked after the new spawn succeeded (restart, manual and automatic switch, close). Tests prove the old token is refused by `bind_root` after restart/switch.
- bind_root: `t.pid()` is the PTY child (the program, not vr-ide); `Root` holds pid + start time (no pid-reuse hit). Bound synchronously right after `spawn_sized`, before control returns to the loop; until then an unbound token makes a connecting bridge wait (≤ 5 s auth deadline) rather than accept — no window where an unbound leader token is honoured.
- Gating: `leader_grant` refuses remote window → Off, no runtime → Off, runtime for another folder → Off, viewer (no lock) → Viewer, no server → Off. All prose paths: no `--mcp-config`, no allow, `AI_DEV_TEAM_NATIVE` removed from env (also for every ordinary agent), one notice. Settings file missing → grant retired, prose (all three or none).
- `permissions.allow` = exactly `["mcp__vr-ide-team__*"]`, from a const, only in a native leader's settings; `prepare`/`prepare_codex` pass `&[]` (body unchanged).
- Argv order `--settings s --mcp-config cfg --plugin-dir d …`: `--plugin-dir` closes claude's variadic `--mcp-config`; `kind_args` always emits it for a claude team run, and the first prompt stays after `--`.
- R25: remote windows go through `remote::spawn` / `remote::restart` before `start_program`; no remote file touched. USER-7 auto-switch: only the grant swap/retire added; limit detection, screen watch and typing unchanged.
- Startup order: `orch::runtime::tick` runs before `team_start::poll` in `background_pass`, so a restored team tab (spawned when its copy check answers in `poll`) sees the runtime started in the same pass.
- i18n: `[team_native]` viewer/off/failed in en and vi, `{error}` placeholder matches the `tf` call.
- Merge: branch contains ec7341b; master has since moved to 85f7430 (P2-8c); `git merge-tree master team/p2-9` is clean.

## Findings

1. **Low — failed bind keeps a native leader with a dead grant.** `crates/vr-ide/src/ai/mod.rs:1094-1101`. When `bind_root` fails (pid gone / not statable) the notice says the leader "works without them", but the leader already has `AI_DEV_TEAM_NATIVE=1` and `--mcp-config`, and the grant stays issued but unbound on the server. An unbound grant switches `classify` into wait mode for every foreign-tree peer (each waits up to the 5 s auth deadline and takes one of the 4 waiting slots) for as long as the tab lives. Practically only reachable when the child died at once. Fix: on `!g.bound`, `team_start::retire(app, grant.take())` before the notice (the Started tuple then carries None).

2. **Low — failed switch keeps the old run's token alive.** `crates/vr-ide/src/ai/switch.rs:1043-1048` (the `Err(e)` arm of `run`). The old run has ended, but its grant stays on the session (token valid, config file with the live token on disk) until the tab is closed or restarted. Not exploitable (root is the dead pid + start time), but it breaks "old token stops working when the run is replaced". Fix: `let old = s.team_grant.take(); … super::team_start::retire(app, old);` in that arm.

3. **Low — auto-switch (USER-7) token reissue is not tested.** `crates/vr-ide/src/ai/team_native_tests.rs:315` covers only `p.manual`; the non-manual arm retires at `switch.rs:1107` on its own line. Fix: one test driving the limit-text auto-switch of a team tab and asserting new token / old revoked / one config (same helpers as the manual test).

4. **Info — exited leader keeps token + config until restart/close.** A leader that exited on its own leaves its grant (0600 file with a live token in the run dir) until Enter-restart or close. Bound to a dead root, so harmless; retiring on exit (where `ai::refresh` notices the end) would keep the disk free of live tokens.

5. **Info — runtime replaced under a running native leader.** Viewer takeover, root change or the window turning remote drops the `McpServer`; a running leader keeps `AI_DEV_TEAM_NATIVE=1` with a token the new server does not know, with no notice. Fail-closed (tools refuse); the guard of P2-10 will then deny its board edits too. Worth one notice per affected leader in a later task (P2-10/P2-14 area).

6. **Info — leader runs without `--strict-mcp-config`.** A repo `.mcp.json` server named `vr-ide-team` (project servers need the user's approval in claude) would collide with ours and would be covered by `mcp__vr-ide-team__*`. Plan only requires the allow-list; consider a notice or refusing native mode when the repo's `.mcp.json` declares that name.

7. **Info — no sweep of leftover `*.leader-*.json` after a crash.** Tokens in them are dead (server memory), so only litter in the run dir; a sweep of files whose `<pid>` is not live at server start would keep it clean.

## Tests

- `cargo test -p vr-ide --lib -- ai::team team_start team_native ai_switch orch::runtime remote_ai` on the branch (run-heavy, CARGO_TARGET_DIR=<wt>/target-rev): does not compile — `orch/tools.rs:3325` `Role::Worker` missing `agent`. Pre-existing on master ec7341b (P2-8b), fixed on master by c87914e; not P2-9 code. The branch must merge master 85f7430 before its own merge.
- Same filter on the merge result `git merge-tree master team/p2-9` (54bad9b, exported to a scratch dir via `git archive`): `168 passed; 1 failed; 2 ignored`. The one failure, `ai::team::tests::team_content_equals_the_tree_with_git_modes` ("the repo tracks the team tree"), is an artifact of the export (no `.git`, so no git index); it has nothing to do with P2-9. All P2-9 tests (team_native, team_start, ai_switch, orch::runtime, remote_ai) pass.
- target-rev and the scratch export deleted after the runs.

## Quick pass

Commit d450533 on team/p2-9 (master 85f7430 already merged in). Verdict: APPROVED.

- Low 1 fixed: when `bind` fails, the start force-kills the native run, drops its usage files, retires the grant (revoke + remove the config), sends one notice and starts again through `start_run(.., native=false)`. The retry never asks for a grant, so there is no second notice, no env and no config. Covered by `team_start_unbound_leader_restarts_on_the_prose_path_with_one_notice` (test seam `FAIL_BIND`, cfg(test) only).
- Low 2 fixed: in the `Err` arm of `switch::run`, `s.team_grant.take()` is retired, so the ended run's token and config go. No test drives this arm. Acceptable without a test for now: it is two lines that do exactly what the tested Ok arms do (`retire` itself is covered by the restart, switch and close tests), and the leftover token was not exploitable anyway (its root is a dead pid + start time). Add a test later if switch.rs changes (P2-14 owns team switches): remove the target account's tool before an auto-switch and check the old token is revoked and no config is left.
- Low 3 fixed: `team_start_automatic_switch_at_a_limit_reissues_the_token` covers the non-manual (USER-7) arm.
- Tests: `cargo test -p vr-ide --lib -- team_start ai_switch orch::runtime` (run-heavy, CARGO_TARGET_DIR=<wt>/target-rev) → `ok. 108 passed; 0 failed`. target-rev deleted.
