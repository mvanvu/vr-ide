# CI2P tests for two untested conditions of the canary sampler

## Files
crates/vr-ide/tests/ssh_e2e.rs

- Tests added: new case in `a_helper_never_read_is_reported` (other command line than the parent); `bytes_of_another_process_with_the_pid_are_not_kept`.
- Commands (logs in qa-artifacts/CI2P/): `cargo test -p vr-ide --test ssh_e2e sampler_bookkeeping` -> 8 passed, 0 failed (rerun after fmt); `cargo fmt --all --check` ok; `cargo clippy --workspace --all-targets -- -D warnings` rc=0.
- Red proof: without the `cmdlines.last() == h.cmdlines.last()` clause the first test fails (left 0, right 1), red-cmdline.log; without the pid reuse filter the second fails (`crossed.is_empty()`), red-pid.log. File restored by cp, cmp equal.
- Snapshots changed: none.
- Deviations from the plan: none.

## Failure cases
- timing under load: n-a: both cases judge fixed process states after the bounded wait in `Kid::start`; no new timing dependency.

## Self-review
The diff is test additions inside `sampler_bookkeeping` only. `passed` is asserted so the empty `crossed` is not vacuous.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff team/ci2`: only module sampler_bookkeeping |
| BASE-3 | pass | red-cmdline.log, red-pid.log |
| BASE-4 | pass | commands above |
| BASE-5 | pass | cargo through run-heavy.sh, nothing left running |
| BASE-6 | pass | one English one-line doc comment on the new test |
| BASE-14 | pass | the run was one background task, not polled |
| BASE-16 | pass | reuses `Kid`, `record_helper`, `helper_problems` |
| BASE-25 | pass | fmt check ok, clippy rc=0 |
| BASE-38 | pass | `git diff --stat`: fmt changed only ssh_e2e.rs |
| BASE-51 | pass | qa-artifacts/CI2P/ssh_e2e.rs.bak, run.sh prints `restored` |
| COST-31 | pass | `## Failure cases` and `## Self-review` above |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | tests only, no model decision added |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | diff and notes name none |

n-a: BASE-2, BASE-9 (no product code) · BASE-7, BASE-24 (no commit or index command) · BASE-8, BASE-17 (no dependency or tool change) · BASE-10 (merged into COST-26) · BASE-11, BASE-12, BASE-13 (own worktree, nothing deleted) · BASE-15, BASE-18, BASE-19 (short task, no task stopped, no sub-agent, notes written once at the end) · BASE-20, BASE-22, BASE-23, BASE-26, BASE-28, BASE-39 (no removal, new name of config, entry path, rewrite, third party or schema) · BASE-21, BASE-27, BASE-29, BASE-30, BASE-31 (no secret, shared data, browser or container) · BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37 (no decision, other system, blocked step, complaint, app scope or runtime defect) · BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45 (no outward write, credential, test setting, access rule, fake adapter or criterion) · BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-52, BASE-53, BASE-54, BASE-55, BASE-56 (test-only task, none exercised) · COST-1, COST-3, COST-5, COST-6, COST-8, COST-10, COST-11, COST-16, COST-22, COST-26, COST-28, COST-34, COST-37, COST-39 (one related test filter and one guard run, no audit, fan-out or long verification) · USER-5, USER-22, USER-25 (no keys, removal or user docs)
