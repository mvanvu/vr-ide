# R9 vr-git: GitExec seam, Options.exec, LocalRunner, READ_COMMANDS + check_args, probe, fence on local spawn
- Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-a303df02af06d1462 (branch worktree-agent-a303df02af06d1462). Nothing staged or committed.
- Tools available: Bash, Read, Edit, Write, Skill, ToolSearch (deferred TaskStop, Monitor), Artifact, Agent (not used, BASE-18), SubagentHandback.

## Progress
- read: board row R9, plan "vr-git seams" + vr-server Git + P-11 + SEC-R22 verify, threat model SEC-R8/SEC-R22, R3 notes (fence API), all of crates/vr-git/src.
- base: the worktree was at b90dac5 (before R3); `git merge --ff-only master` moved it to 353efd1 (Merge R3) so `vr_core::fence` exists. Fast-forward only, no commit, no checkout/stash.
- built (before the ENOSPC stop, notes not updated then): `src/exec.rs` (GitExec, PathProbe, probe_local/canonicalize_local behind the fence, crate `Git` wrapper that runs check_args before every exec call), `src/read_commands.rs` (READ_COMMANDS, ALWAYS_REFUSED, check_args, GitRefused, MAX_ARGS) + unit tests, `src/cmd.rs` (`Git` -> exported `LocalRunner: GitExec`, `Options.exec`, `FIXED_CONFIG`/`Limits`/`Output` public, fence in `LocalRunner::run` and in `spawn`), `src/repo.rs` (discover/canonicalize through probe/canonicalize), `src/worker.rs` (stamps via one probe call; ref names confined to Normal components), `tests/exec.rs`, `tests/fence.rs`.
- resume after disk-full: 59 GB free; checked every changed/new file for truncation: all files end on complete items (closing braces of the last test), `git diff` shows coherent hunks only. Running `cargo test -p vr-git` (run-heavy).
- tests: `run-heavy.sh cargo test -p vr-git` -> exit=0 (lib 28, bench 0+1 ignored, exec 5, fence 5, read 14, security 27, worker 9; all ok).
- clippy: `run-heavy.sh cargo clippy -p vr-git --all-targets -- -D warnings` -> `Finished dev profile`, exit=0. `cargo fmt -p vr-git --check` -> exit=0, no output.
- mutation: `check_args` made to return Ok for any non-empty argv -> 10 lib tests FAILED (`exec::tests::calls_off_the_allow_list_never_reach_the_exec`, 9 `read_commands::tests::*`); restored, `cmp` against backup identical; lib/exec/fence rerun green (28/5/5).

## Files changed
- crates/vr-git/src/cmd.rs, crates/vr-git/src/lib.rs, crates/vr-git/src/repo.rs, crates/vr-git/src/worker.rs (modified)
- crates/vr-git/src/exec.rs, crates/vr-git/src/read_commands.rs, crates/vr-git/tests/exec.rs, crates/vr-git/tests/fence.rs (new)

## Contract notes (for R13 / R19)
- `GitExec` exactly as the plan; `PathProbe` has the plan's fields plus `ino: u64` (0 when the exec cannot tell; the wire probe carries none, so R19 sets 0). Local `HEAD_MAX` = 4096; the wire limit (256) is the server's (R13).
- `Options.exec: Option<Arc<dyn GitExec>>`; `Options` Debug is hand-written (exec is not Debug).
- `check_args(&[&[u8]]) -> Result<(), GitRefused>`; crate `Git::run` calls it before every exec call (any exec), `LocalRunner::run` calls it too (server uses LocalRunner directly). New `GitError::Refused(GitRefused)`.
- Exported for the helper: `LocalRunner`, `Limits`, `Output`, `FIXED_CONFIG`, `READ_COMMANDS`, `OID`, `MAX_ARGS`.
- Fence (SEC-R8): `probe_local`/`canonicalize_local` (refused = missing), `LocalRunner::run` and the single `spawn` (covers the driver-config read too).

## Reuse
| Need | Reused | Note |
|---|---|---|
| Fence | `vr_core::fence::check` (R3) | no second checker |
| Hardened runner | existing `Git` renamed `LocalRunner` | same code locally and on the server |
| OID check | `parse::is_oid` | for the `<oid>` class word |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-R12 | pass | seam part: queries run unchanged through any `GitExec` (`tests/exec.rs::every_vr_git_call_passes_check_args_and_answers_like_the_local_runner`, `discover_resolve_and_stamps_go_through_the_exec`); end-to-end over the server is R13/R19 |
| SEC-R8 | pass | `tests/fence.rs` (decoy repo never discovered, armed repo cannot run/probe, relative/`..` refused, trap panics before git starts, allowed repo keeps working) |
| SEC-R22 | pass | `read_commands` unit tests incl. `threat_model_words_are_refused` (`--output=/x`, `-c core.sshCommand=x`, `--upload-pack=x`); `local_runner_refuses_argv_off_the_list_before_spawning`; `forced_config_is_exported_for_the_helper`; mutation turns 10 tests red |
| BASE-1 | pass | only the board's files changed |
| BASE-2 | pass | plan signatures kept; `PathProbe.ino` addition listed above |
| BASE-4 | pass | commands section above |
| BASE-5 / COST-1 | pass | test and clippy via run-heavy.sh |
| BASE-6 | pass | English, why-comments |
| BASE-9 | pass | allow-list fails closed; refusal holds no argv text; fence on every local fs/spawn touch |
| BASE-10 | pass | crate tests + clippy only (board commands) |
| BASE-14 / COST-3 | pass | test run as background task, turn ended until notified |
| BASE-15 / COST-9 | pass | nothing left running |
| BASE-16 | pass | Reuse table |
| BASE-17 / BASE-18 | pass | nothing installed; no agents |
| BASE-19 | pass | progress lines (gap at the ENOSPC stop, filled on resume) |
| BASE-24 | pass | nothing staged or committed |
| BASE-51 | pass | mutation restored, `cmp` identical |

n-a: BASE-3 red output was not kept from the pre-stop session (mutation evidence given instead) · BASE-7 (no commit) · BASE-8 (no dependency change) · UI/browser/e2e COST rules (no UI)
