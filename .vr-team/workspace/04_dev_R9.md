# R9 vr-git: GitExec seam, Options.exec, LocalRunner, READ_COMMANDS + check_args, probe, fence on local spawn
- Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-a303df02af06d1462 (branch worktree-agent-a303df02af06d1462). Nothing staged or committed.
- Tools available: Bash, Read, Edit, Write, Skill, ToolSearch (deferred TaskStop, Monitor), Artifact, Agent (not used, BASE-18), SubagentHandback.

## Progress
- read: board row R9, plan "vr-git seams" + vr-server Git + P-11 + SEC-R22 verify, threat model SEC-R8/SEC-R22, R3 notes (fence API), all of crates/vr-git/src.
- base: the worktree was at b90dac5 (before R3); `git merge --ff-only master` moved it to 353efd1 (Merge R3) so `vr_core::fence` exists. Fast-forward only, no commit, no checkout/stash.
- built (before the ENOSPC stop, notes not updated then): `src/exec.rs` (GitExec, PathProbe, probe_local/canonicalize_local behind the fence, crate `Git` wrapper that runs check_args before every exec call), `src/read_commands.rs` (READ_COMMANDS, ALWAYS_REFUSED, check_args, GitRefused, MAX_ARGS) + unit tests, `src/cmd.rs` (`Git` -> exported `LocalRunner: GitExec`, `Options.exec`, `FIXED_CONFIG`/`Limits`/`Output` public, fence in `LocalRunner::run` and in `spawn`), `src/repo.rs` (discover/canonicalize through probe/canonicalize), `src/worker.rs` (stamps via one probe call; ref names confined to Normal components), `tests/exec.rs`, `tests/fence.rs`. Pre-stop red/green logs: qa-artifacts/R9/{red,red-int,green,crate}.log.
- resume after disk-full: 59 GB free; checked every changed/new file and the qa-artifacts/R9 logs for truncation: all source files end on complete items (closing braces of the last test), `git diff` shows coherent hunks only, the logs end on complete `test result` lines.
- tests: `run-heavy.sh cargo test -p vr-git` -> exit=0 (lib 28, bench 0+1 ignored, exec 5, fence 5, read 14, security 27, worker 9; all ok) (test.log).
- clippy: `run-heavy.sh cargo clippy -p vr-git --all-targets -- -D warnings` -> `Finished dev profile`, exit=0 (clippy.log). `cargo fmt -p vr-git --check` -> exit=0, no output.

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

## Leader gate round (DONE sent back: BASE-25, full ID list, BASE-3)
- Guard as written (BASE-25), whole workspace from this worktree: `run-heavy.sh sh -c "cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings"` -> fmt silent, clippy `Finished `dev` profile [unoptimized + debuginfo] target(s) in 2m 12s`, `exit=0` (log: qa-artifacts/R9/guard.log). The only warnings are cargo manifest lints `unused dependency` in the vr-fs, vr-ide, vr-proto, vr-remote, vr-server and vr-term manifests (dependencies declared ahead for later R tasks); none in the vr-git manifest; out of scope for R9.
- Red evidence (BASE-3). The pre-stop red runs survived the ENOSPC: qa-artifacts/R9/red.log (lib: `exec::tests::calls_off_the_allow_list_never_reach_the_exec` and 7 `read_commands::tests::*` FAILED) and red-int.log (exec: 3 FAILED, fence: 4 FAILED), taken before the code was complete. New mutations now, each on the real file with a backup copy in the session scratchpad, restored by `cp` and checked by `cmp` (BASE-51):

  | # | Mutation | Run | Result |
  |---|---|---|---|
  | M0 | `check_args` returns Ok for any non-empty argv | `--lib --test exec` | 10 lib FAILED (mut.log) |
  | M1 | both `vr_core::fence::check(cwd)` in `LocalRunner::run` and `spawn` removed | `--test fence --test exec` | fence 3 FAILED: `a_repo_found_before_arming_cannot_run_or_probe`, `local_runner_refuses_decoy_relative_and_parent_paths`, `trap_mode_panics_before_git_starts` (m1.log) |
  | M2 | fence removed from `probe_local` and `canonicalize_local` | `--test fence --test exec` | fence 2 FAILED: `a_decoy_repo_is_never_discovered`, `local_runner_refuses_decoy_relative_and_parent_paths` (m2.log) |
  | M3 | probe/canonicalize no longer go through the exec (local disk instead) in `Git::probe`, `Git::canonicalize`, `probe_with` | `--lib`; `--test exec` | lib `exec::tests::probe_canonicalize_and_shutdown_go_to_the_exec` FAILED (m3.log); exec `discover_resolve_and_stamps_go_through_the_exec` FAILED (m3b.log) |

- Restore: `cmp` of src/exec.rs, src/cmd.rs, src/read_commands.rs against the backups -> identical; `grep -rn MUTATION crates/vr-git/src` -> none; rerun `--lib --test exec --test fence` -> 28/5/5 ok, `exit=0` (final.log).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-R12 | pass | seam part: queries answer the same through any `GitExec` (`tests/exec.rs::every_vr_git_call_passes_check_args_and_answers_like_the_local_runner`, `discover_resolve_and_stamps_go_through_the_exec`); end-to-end over the server is R13/R19 |
| SEC-R8 | pass | `tests/fence.rs` 5 tests; M1/M2 turn them red |
| SEC-R22 | pass | `read_commands` unit tests incl. `threat_model_words_are_refused` (`--output=/x`, `-c core.sshCommand=x`, `--upload-pack=x`); `local_runner_refuses_argv_off_the_list_before_spawning`; `forced_config_is_exported_for_the_helper`; M0 turns 10 red |
| BASE-1 | pass | only the board's files: src/{cmd,lib,repo,worker,exec,read_commands}.rs, tests/{exec,fence}.rs |
| BASE-2 | pass | plan signatures kept; the `PathProbe.ino` addition is listed under Contract notes |
| BASE-3 | pass | red.log / red-int.log (pre-stop) + M0–M3 table above |
| BASE-4 | pass | commands with trimmed output in Progress and the gate round |
| BASE-5 | pass | crate tests, clippy and the guard through run-heavy.sh |
| BASE-6 | pass | English, comments explain why only |
| BASE-9 | pass | allow-list fails closed; `GitRefused` holds no argv text; fence on every local fs/spawn touch point |
| BASE-10 | pass | board commands only (crate tests, crate clippy) plus the guard the leader asked for |
| BASE-11 | pass | no stash/checkout/restore; only `git merge --ff-only master` at the start (recorded); mutations undone with cp + cmp |
| BASE-14 | pass | long runs (crate tests, guard) as background tasks, turn ended until notified; no polling |
| BASE-15 | pass | only my own background tasks, each ended by itself; nothing killed by name |
| BASE-16 | pass | Reuse table |
| BASE-17 | pass | nothing installed or upgraded |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress lines; the gap at the ENOSPC stop was filled on resume |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard exactly as written, through run-heavy.sh, output quoted above |
| BASE-38 | pass | `cargo fmt --all --check` silent (no repo-wide reformat run) |
| BASE-46 | pass | tests ran on the final, restored code (final.log) |
| BASE-51 | pass | three files mutated, all `cmp` identical after restore |
| COST-1 | pass | heavy runs via run-heavy.sh; related runs named the test binaries |
| COST-3 | pass | no sleep/poll |
| COST-8 | pass | Edit/Write for code; sed only for single-line mutations, restored by cp |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related test output quoted |
| COST-13 | pass | logs and throwaway copies in qa-artifacts/R9/ and the session scratchpad |
| COST-16 | pass | guard output in qa-artifacts/R9/guard.log; only its tail and warning lines were read |

n-a: BASE-7 (no commit in this task) · BASE-8 (no dependency change) · BASE-12 (nothing written outside the repo except team files and scratchpad logs) · BASE-13 (no untracked file deleted, no shared environment changed) · BASE-20 (nothing public removed; the private `Git` runner became `LocalRunner` inside the crate) · BASE-21 (no secrets in output) · BASE-22 (no new config or env names) · BASE-23 (one entry path per API; the local and exec paths are both tested) · BASE-26 (not a rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (own code) · BASE-29 (no browser) · BASE-31 (no container) · BASE-32 (plan decisions kept, none changed) · BASE-33 (no external system) · BASE-34 (no blocked step) · BASE-35 (no USER rule covers vr-git paths) · BASE-36 (vr-git is in scope) · BASE-37 (not a runtime defect fix) · BASE-39 (no schema) · BASE-40 (no outward write) · BASE-41 (no sign-in) · BASE-42 (no test settings changed) · BASE-43 (no access rule) · BASE-44 (no fake data adapter flow) · BASE-45 (AC-R12 is in 01_spec-remote.md) · BASE-47 (no computed value changed) · BASE-48 (no machine state claimed) · BASE-49 (no program probed with --help) · BASE-50 (developer, not verifier) · COST-2, COST-4, COST-5, COST-6, COST-7, COST-11, COST-12, COST-14, COST-15, COST-17, COST-18, COST-19, COST-20, COST-21 (no UI, browser, e2e, goldens, CI, full suite or qc role in this task)
