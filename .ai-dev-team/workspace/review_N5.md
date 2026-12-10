# Review N5 (commit 375d375) - CHANGES_REQUESTED

## Findings
[major] crates/vr-proto/src/msg.rs (RpcError, `NoTool` removed before `Proto`) - the hello mismatch no longer refuses cleanly in either direction
Scenario: variants are encoded by index (golden `Err.NoTool ...0111` = tag 17; old `Proto` = 18, `Io` = 19). Removing `NoTool` moves `Proto` to 17 and `Io` to 18. PROTO 2 helper (the published v0.1.0) vs PROTO 3 app: the helper refuses the Hello with `Err(Proto{server:2})` = tag 18, which the new client decodes as `Io{kind,msg}` -> short frame -> decode/Frame violation (`ConnectError::Protocol`) instead of `ConnectError::Proto` -> `FailReason::Version` (supervisor.rs:265). Reverse: PROTO 3 server's `Proto{server:3}` = tag 17 reads as `NoTool` in an old client, leaving trailing bytes. Hello (Request tag 0) and Welcome (Response tag 0) did not move, so the server does detect the mismatch; only the error answer is misread. The PROTO bump itself is correct but does not cover this. Tests do not catch it: conn.rs and session.rs run the same codec on both sides.
Fix: keep `Proto`, `Io`, `BadRequest` at their old tags: leave a reserved placeholder variant at the old `NoTool` slot (e.g. `Reserved17`, never sent, rejected by `Bounded`/mapped to BadRequest text), or move `Proto` to the end only if the old client also reads it at the same index (it does not); the placeholder is the only way to keep both directions. Add a golden/test that pins the `Err.Proto` bytes to the PROTO 2 encoding.

[minor] crates/vr-server/tests/pty.rs (deleted env part of `pty_agent_gets_argv_only_allowed_env_...`) - end-to-end env filtering of client vars (TERM forced, VR_SERVER_*, LD_PRELOAD, PATH not client-controlled) now only has the `child_env` unit test; the shell path was not asserted end to end. Equivalent coverage exists for the client allow-list (vr-remote canary test). Fix: optionally keep an e2e shell check (`exec env`) with the same client_env table.

## Verified
- Removed fully: `git grep` at 375d375 shows no Program::Agent/AgentTool/NoTool/ToolName/Which/Found/find_tool/WHICH_MAX/TOOL_NAME_MAX/AGENT_ARGS in proto/server/remote/app code; only the PROTO comment and the stale golden server.txt line (intentional, bless at gate).
- PTY spawn: `child_env` still drops VR_SERVER_*/VR_IDE_*, forces TERM, allow-lists client vars; stdio/close-on-exec code untouched; only the relative-PATH trim for agents removed with the agent. Shell path unchanged (shell_home applies as before).
- Converted tests: `exec fakeprog <mode>` through the login shell keeps same pid/escape/drop/reattach assertions; marker counts unchanged (3 = program + two escapees). Deleted tests covered only agent argv, which/find_tool, NoTool.
- conn.rs/session.rs now use PROTO 2 / PROTO-1 clients; fine.
- USER-4 pass, USER-21 pass (CLAUDE_*/CODEX_* strings are generic env canaries, no user project/host names), USER-20 pass (no cargo run by me).

## Files read
crates/vr-proto/src/{lib,limits,msg}.rs, crates/vr-server/src/{pty,dispatch}.rs, crates/vr-remote/src/{pty,session,remote,fs,error}.rs (all via the diff), tests diffs in vr-proto/vr-server/vr-remote, 04_dev_N5.md, msg.rs RpcError at the parent state.

## Rule check N5
| Rule | Status | Evidence |
|---|---|---|
| AI-only protocol parts gone | pass | git grep at commit |
| Remaining protocol unchanged / PROTO covers tag shifts | FAIL | RpcError::Proto/Io/BadRequest tags shift; Hello/Welcome stable but refusal answer misdecoded |
| PTY env filter + stdio isolation | pass | child_env unit tests, fds test kept |
| Converted tests not loosened | pass (minor note) | env e2e dropped, unit remains |
| Deleted tests only removed features | pass | |
| USER-4 | pass | |
| USER-21 | pass | |

## Round 1 re-check (commit 3f9d503) - APPROVED
- Finding 1 fixed: `RpcError::Retired` sits in the old NoTool slot (tag 17), so Proto/Io/BadRequest stay 18/19/20. `the_version_refusal_keeps_its_proto_2_bytes` pins `...\x01\x12\x02` (Err, tag 18, server 2) for both decode and encode; tag arithmetic checked against the enum order. Hello/Welcome stay tag 0, so both directions refuse as `ConnectError::Proto`.
- Retired if received: `Bounded` Ok, `rpc_text` gives "retired error", `kind_of` maps to `K::Other`, server `error_kind` falls to the `_` arm; no panic, no unreachable. Never sent.
- Finding 2 fixed: `pty_shell_gets_only_allowed_client_env_and_no_helper_private_variables` restores the deleted e2e assertions through Program::Shell + `exec fakeprog env` (same table, TERM forced, VR_SERVER_* absent, SERVER_OWN kept, PATH/LD_PRELOAD/tokens not leaked); the `env` mode of fakeprog exists. Not loosened.
- Note: goldens (client/server.txt) still stale by design; the new test is independent of them. Tests run at the gate.
