# N5 notes: AI-only wire protocol removed

## Progress
- vr-proto: removed `Program::Agent`, `AgentTool`, `Request::Which`, `Response::Found`, `RpcError::NoTool`, the `Rule::ToolName` rule, `WHICH_MAX`, `AGENT_ARGS_MAX`, `TOOL_NAME_MAX` and their bounds. `PROTO` 2 -> 3 (comment in lib.rs).
- Version mismatch path unchanged: server refuses a Hello whose proto differs (`RpcError::Proto { server }`), client maps it to `ConnectError::Proto`. A PROTO 2 helper vs PROTO 3 app is refused at the hello by that path.
- vr-server: `pty.rs` lost the Which handler, `find_tool`, `valid_tool_name`, `absolute_path`, the `agent` flag of `child_env`/`launch`; `dispatch.rs` no longer routes Which.
- vr-remote: `pty.rs` lost `Remote::which`/`try_which` (no callers outside tests); `session.rs` lost `Op::Which`; `remote.rs`, `fs.rs`, `error.rs` lost the removed variants.
- Tests: golden.rs/codec.rs entries removed (PtyOpen golden now uses Shell); conn.rs refuses a PROTO 2 hello (was PROTO 1); session.rs welcome case uses PROTO - 1. The fake `claude` program in vr-server/tests (pty.rs, drop.rs) and vr-remote/tests (common/mod.rs, e2e_drop.rs) is now `fakeprog`, started through a login shell that runs `exec fakeprog <mode>` (same process, same pid). Deleted the agent argv/env/`which` tests (`pty_agent_gets_argv_only_allowed_env...` env part, `pty_agents_and_which...`, remote `which_*`); the stdio-only-PTY check is kept as `pty_child_has_only_the_pty_as_stdio`. Env filtering stays covered by `child_env` unit tests and the remote env allow-list tests (their CLAUDE_*/CODEX_* names are generic "must not reach the child" canaries, left as is).
- vr-ide: untouched (it compiles; it only uses `Program::Shell`).
- One queued `cargo check --workspace --all-targets` ran: Finished, no warnings (a first run failed on a stray derive in msg.rs, fixed, second run clean).

## Files changed
crates/vr-proto/src/{lib,limits,msg}.rs; crates/vr-proto/tests/{golden,codec}.rs; crates/vr-server/src/{pty,dispatch}.rs; crates/vr-server/tests/{pty,drop,conn}.rs; crates/vr-remote/src/{pty,session,remote,fs,error}.rs; crates/vr-remote/tests/{pty,session,e2e_drop}.rs; crates/vr-remote/tests/common/mod.rs.

## Held for the gate (USER-20, heavy)
1. Regenerate goldens once (variant indices after Which/Found/NoTool shifted, Hello proto bytes changed; I did not hand-edit them): `VR_PROTO_BLESS=1 cargo test -p vr-proto --test golden`, then run it again without the variable. Goldens affected: crates/vr-proto/tests/golden/client.txt (Req.Which, Req.PtyOpen, Req.PtyOpen.Codex removed/changed and later indices), server.txt (Res.Found, Err.NoTool removed). marker.txt is expected unchanged.
2. dist/server rebuild: tools are present on this machine (zig, cargo-zigbuild, both musl targets installed), so nothing is held for a missing tool; it is only heavy: `$TEAM_BIN/run-heavy.sh scripts/build-server.sh` (writes ignored dist/server/<triple>/vr-server and dist/server/manifest.toml, which build.rs compiles into vr-remote). Then `scripts/build-server.sh --check`.
3. crates/vr-remote/server-release.toml NOT changed: it pins sha256/size of the PUBLISHED v0.1.0 helper binaries and is rewritten only by `scripts/build-server.sh --release` in the release workflow. Until a new release is cut, an app with PROTO 3 that downloads the published v0.1.0 helper (PROTO 2) is refused by the existing Proto mismatch path. Leader decision: cut/bump a release (version + `--release`) after the gate.
4. Related tests: `cargo test -p vr-proto`, `-p vr-server` (pty, drop, conn tests were converted to drive `exec fakeprog` through the login shell and are the most likely to need a tweak), `-p vr-remote` (pty, session, e2e_drop; e2e needs dist/server rebuilt first).

## Snapshots altered
crates/vr-proto/tests/golden/client.txt, server.txt (stale until blessed).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-4 "vr-ide stays self-contained" | pass | no new dependency or external tool; only removals and in-repo test changes |
| USER-13 "vr-ide code is the primary decision maker" | pass | version mismatch stays decided by the hello check in code (PROTO compare), no model/user step added |
| USER-20 "Rust builds never run in parallel and never per task" | pass | one queued `cargo check --workspace --all-targets` plus one re-run after the failed first; no tests/clippy/build; golden bless, dist rebuild and tests listed for the gate |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | none named |
| BASE-11 | pass | worked on the main tree without checkout/restore/stash/switch |
| BASE-38 | pass | rustfmt run only on the files I changed |
| BASE-54 | pass | build output only in qa-artifacts/NOAI/target |
| COST-5 | pass | nothing left running |
| COST-15 | n-a | goldens not regenerated now; one bless run held for the gate after code is final |

## Round 1
1. [major] `RpcError` tag shift: added `RpcError::Retired` in the old `NoTool` slot (after `GitRefused`, before `Proto`), so `Proto`/`Io`/`BadRequest` keep tags 18/19/20 and the PROTO 2 refusal bytes stay readable in both directions. Handled in vr-proto limits.rs, vr-remote fs.rs and error.rs, golden.rs (`error_name`, `errors()`). `Hello` (Request tag 0) and `Welcome` (Response tag 0) did not move, so the hello itself still decodes both ways. Added golden.rs test `the_version_refusal_keeps_its_proto_2_bytes` (pins `03000000 01000000 02 01 12 02` for `Err(Proto{server:2})`, decode and encode). Red-proof mutation (not run, USER-20): delete the `Retired` variant, then that test fails (tag 0x11). Also fixed the stale counts in golden.rs: `REQUESTS` 24->23, `RESPONSES` 15->14 (`ERRORS` stays 21: Retired replaces NoTool). Err.Proto/Err.Io/Err.BadRequest lines in golden/server.txt keep their pre-N5 bytes, so the bless run only drops Err.NoTool -> becomes Err.Retired and the Which/Found lines.
2. [minor] Added `pty_shell_gets_only_allowed_client_env_and_no_helper_private_variables` in crates/vr-server/tests/pty.rs: shell path, `exec fakeprog env`, same client_env table (PATH of the shell is not asserted equal to the helper's since relative-entry stripping was agent-only).
- Compile check: `cargo check -p vr-proto -p vr-server -p vr-remote --all-targets` queued once (result in the report).
- Gate: golden bless + the new test + `cargo test -p vr-server --test pty`.
