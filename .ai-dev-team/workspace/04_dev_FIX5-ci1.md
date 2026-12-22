# FIX5-CI1: two real-sshd tests stale after D-FIX5-15; CI stops at the first red binary
Worktree `.worktrees/fix5-int` (a951943f). Started 2026-12-23 about 04:28. Side `be`. State: DONE.

## Progress
- Rules, KEY notes, decisions and CI log read. Cause confirmed in code: `in_plain_known_hosts` (`attempt.rs`) is false for a file other than `$HOME/.ssh/known_hosts`, and `connector.rs` then drops ssh's names, so no hint. The test sshd uses a custom `UserKnownHostsFile`. The product is right; the two assertions were old.
- 04:30 container image built; 04:36 both tests red on unchanged code, as in CI (13 passed, 2 failed, lines 1798 and 2067).
- 04:37 tests updated, 16/16 green; two mutations red; 04:46 every unreached binary green; 04:50 ssh_e2e 5/5; 04:55 guard and final-file rerun green.

## Files changed
- `crates/vr-ide/tests/ssh_e2e.rs`: both stale cases now check an empty hint and a Details with no command (only Close); new case for the default file; module and test docs.
- `.github/workflows/test.yml`: `--no-fail-fast` on the `test` job's cargo test.

## Tests added
- `real_sshd_changed_key_in_the_default_file_offers_a_command_that_works`: child process of the test binary with a private `HOME`; real sshd; hint is `ssh-keygen -R '[127.0.0.1]:<port>'`, Copy Command copies it, running it (with `-f` on the private file) removes the old key only, Retry asks about the new key and connects.
- Unit test of the decision itself: `flow_err_tests::a_key_kept_in_another_file_gives_no_removal_command`.

## Commands run and results
All logs in `qa-artifacts/FIX5-ci1/`.
- Unchanged code, container: `ssh_e2e` 13 passed, 2 failed (`red-unchanged.log`).
- Mutations of `in_plain_known_hosts`, undone from a copy (`cmp` ok): always false, the new case fails; always true, the two custom-file cases fail (`mut-false.log`, `mut-true.log`).
- Container, `--skip remote_guard_`: 56 binaries (every one of vr-media, vr-proto, vr-remote, vr-search, vr-server, vr-syntax, vr-term, vr-window, plus `ssh_sources` and `ssh_e2e`). First run 1251 passed, 3 failed, 13 ignored (`unreached-first-env.log`). The 3 were my container: `HOME` under `/tmp` and unlike the password database (`testkit`, `install`), empty Unix socket table under `--network none` (`e2e_drop`). Runner script fixed, those 3 binaries rerun green (6/6, 30/30, 9/9, `rerun.log`): 1254 passed, 0 failed.
- `shell_integration` again with zsh in the image: 13/13, the zsh case ran (`zsh.log`). `ssh_sources` 15/15, `e2e_sshd` 1/1.
- `cargo test --workspace --locked --no-fail-fast --doc` on the host: 11 passed, 0 failed (`doc.log`).
- `ssh_e2e` 5 times: 16/16 each (`e2e-1.log` to `e2e-5.log`); once more after the comment trim: 16/16 (`e2e-final.log`).
- Guard `cargo fmt --all --check && cargo clippy --workspace --all-targets --locked -- -D warnings`: rc 0 (`guard.log`); after the comment trim, `rustfmt --check` and clippy of `ssh_e2e`: clean.

## CI-like container
Image `vr-ide-ci-test` (kept; `ctx/Dockerfile`), `run.sh` and `in-container.sh`: uid 1000, own empty `HOME`, 4 CPUs, ptrace, no network, no COLORTERM; mounts the worktree, `dist` (read-only) and this folder. Binaries built on the host (same Ubuntu 24.04). No container left.
Not run here: the `remote_guard` sweep and the binaries CI had already passed (no source outside `ssh_e2e.rs` changed).

## Deviations
- `HOME` in the container is the image user's `/home/ubuntu` (private to the container), not a temp folder, to match a runner.
- The helper is the existing `dist/server`; no commit to the helper's crates since it was built.

## Out-of-scope issues
- `ssh-keygen -R` takes its default file from the password database while vr-ide compares with `$HOME/.ssh/known_hosts`. They differ only if `HOME` is overridden and the client config names that file.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| real sshd, keys, window harness | `ssh_e2e.rs`, `vr-remote/tests/common` | reused `RealSshd`, `World`, `keygen`, `private_dir` |

## Failure cases
- Command offered for a custom file: `real_sshd_unknown_host_key_asks_and_changed_key_blocks`, `real_sshd_sshfp_mismatch_is_refused_without_a_dialog`.
- Empty hint where a command is due, or a command that removes a valid key: `real_sshd_changed_key_in_the_default_file_offers_a_command_that_works`.
- Test writes the real `~/.ssh`: n-a: private `HOME` in the child, and `ssh-keygen` is given `-f`.
- Child filter matches no test and passes: the parent requires `1 passed`.

## Self-review
Assertions are exact (`hint == ""`, full command, file content), not loosened. The new case holds `serial()` in the parent so no other case samples processes meanwhile.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: `ssh_e2e.rs`, `test.yml` |
| BASE-3 | pass | `red-unchanged.log`, `mut-false.log`, `mut-true.log` |
| BASE-4 | pass | Commands section |
| BASE-5 | pass | builds through `run-heavy.sh`; test binaries ran in containers capped at 4 CPUs |
| BASE-6 | pass | changed doc comments are 3 lines or the file header |
| BASE-10 | pass | unreached binaries run once, then only the 3 affected (USER-28) |
| BASE-14 | pass | long commands ran as background tasks, no polling |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | notes created before the first change |
| BASE-24 | pass | no git index or history command |
| BASE-25 | pass | `guard.log`, rc 0 |
| BASE-37 | pass | CI failure replayed in the container, `red-unchanged.log` |
| BASE-38 | pass | only `rustfmt --check` on `ssh_e2e.rs` |
| BASE-46 | pass | `e2e-final.log` |
| BASE-51 | pass | `attempt.orig.rs`, `cp` back and `cmp` |
| BASE-54 | pass | only `qa-artifacts/FIX5-ci1/` and the worktree `target/` |
| BASE-56 | pass | one new case, no product change |
| COST-1 | pass | `run-heavy.sh` for builds and clippy |
| COST-3 | pass | no sleep or poll loop |
| COST-9 | pass | `docker ps -a --filter ancestor=vr-ide-ci-test`: 0 |
| COST-31 | pass | Failure cases and Self-review sections |

n-a: BASE-2, BASE-23, BASE-26, BASE-39, BASE-47, BASE-53 (no product code or stored data changed) · BASE-7 (no commit) · BASE-8, BASE-17 (no project dependency or host toolchain change) · BASE-9, BASE-21 (no security code or secret) · BASE-11, BASE-13, BASE-27, BASE-30 (no shared tree, environment or data touched) · BASE-12, BASE-40, BASE-41, BASE-43 (no other repository, outward write or access) · BASE-15 (no process stopped) · BASE-18 (no sub-agent) · BASE-20 (nothing removed) · BASE-22 (no new named file in the repository) · BASE-28, BASE-29, BASE-36 (no third-party code, browser or app scope) · BASE-31 (container ran as uid 1000) · BASE-32, BASE-35 (D-FIX5-13, 15, 18 and user rules of the brief followed) · BASE-33, BASE-34 (no deploy; a guard denial of a heredoc script was answered with the Edit tool) · BASE-42, BASE-44, BASE-45, BASE-55 (no runner setting, fake, spec criterion or e2e suite layout changed) · BASE-48, BASE-49, BASE-50, BASE-52 (no external state, usage, verification role or request list)
n-a: COST-2, COST-4, COST-5, COST-6, COST-7, COST-8, COST-10, COST-11, COST-12, COST-13, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-39, COST-40 (leader, qc, review or batch-mode rules, or nothing of the kind in this task)

## Quick pass 1
Finding (`review_FIX5-ci1.md`): the default-file case took its child path whenever `VR_E2E_OWN_HOME` was present, so a preset variable made it overwrite the real `~/.ssh/known_hosts`. Base c5bc62e5; only `crates/vr-ide/tests/ssh_e2e.rs`.

Fix, two independent guards:
- The child path needs `HOME` equal to the variable's value and a `HOME` name with the temp-home prefix `e2h-`; anything else spawns a child with a new temp home.
- The child creates `.ssh` with `create_dir`, which fails on an existing one, so a `known_hosts` that was there before is never written.

Evidence (container only; `qp1-probe.sh` puts a sentinel in that `HOME`'s `known_hosts`):
- Old code, `VR_E2E_OWN_HOME=1`: passed and replaced the sentinel with its own two host lines (`qp1-old.log`).
- New code (`qp1-new.log`): value `1`, and value equal to `HOME=/home/ubuntu`: 1 passed, sentinel unchanged. Value equal to a `HOME` named `e2h-taken` that already has `.ssh`: the case fails before writing, sentinel unchanged.
- `ssh_e2e` in full on the final file: 16 passed, 0 failed (`qp1-e2e.log`).
- `cargo clippy -p vr-ide --tests --locked -- -D warnings`: rc 0; `cargo fmt --all --check`: rc 0.
- No container left; no git index or history command.
