# FIX5-INT merge and early test gate

- Result: conflict resolved; gate green except 19 environment reds. No product defect, no flake, no snapshot change.
- Files changed (worktree `.worktrees/fix5-int`, unstaged over the open merge):
  - `crates/vr-ide/src/app.rs` — conflict: both fields `mouse_held` and `pointer_at` kept with their comments (still `UU` until staged).
  - `crates/vr-ide/src/pointer_tests.rs` — two join tests.
- Tests added: `pointer_tests::a_drag_that_ends_off_the_window_holds_no_button_and_no_pointer`, `pointer_tests::the_edited_connection_row_and_its_connect_are_hands`.
- Edit methods: Edit and Write tools; `perl` only for the temporary mutation, undone by `cp`.

## Meeting points checked
- `handle_mouse_at`: `mouse_held` is updated before the off-window return, so an off-window `Moved` releases it and also clears `pointer_at` and the divider hover. The window sends that event only with no button held (`vr-window/src/input/mouse.rs` `left` / `off_window`); a pointer that leaves during a drag reports `Drag` at clamped cells, so the question stays held and the pointer is the I-beam. `FocusLost` clears `mouse_held` (`event_loop.rs`); existing test in `remote_lifecycle_tests.rs` covers release, motion, off the window and focus loss.
- "connection edited · Connect": every Explorer row is a click target, so the hand shows; now covered by a test. "Reconnect / Not now" and the edited Details are dialogs, covered by the dialog hit test.
- `commands/terminal.rs`, `commands/explorer.rs`, `commands/explorer_ssh.rs`, i18n, `docs/usage.md`: no mismatch found. No `terminal.agent`, "agent terminal" or `[agent]` hit in `crates`, `docs`, README (the two `ctrl+shift+a` hits are key-parsing tests).

## Commands (logs in `qa-artifacts/FIX5-int/`)
- `cargo fmt --all --check` — exit 0 (again after the last edit and restore: `fmt ok`).
- `run-heavy.sh cargo clippy --workspace --all-targets --locked -- -D warnings` — exit 0 (`clippy.log`).
- `env -u COLORTERM run-heavy.sh cargo test --workspace --locked --no-fail-fast -- --skip remote_guard_` — exit 101; 4016 passed, 19 failed, 28 ignored (`test.log`).
- `run-heavy.sh cargo test -p vr-ide --test remote_guard` — `36 passed; 0 failed; 1 ignored` (`remote_guard.log`).
- Red proof (`red.log`): with the release arm and `explorer::click_target` mutated, both new tests FAILED (`left: Some(Left) right: None`; `left: Text right: Hand`).
- `run-heavy.sh cargo test -p vr-ide --lib --locked -- pointer_tests` — `28 passed; 0 failed` (`green.log`).
- Experiment undo: `cmp app.rs app.rs.orig` -> identical (`app restored`); `cmp commands/explorer.rs explorer.rs.orig` -> identical (`explorer restored`); copies deleted.

## Red tests (19, all env-red)
| Target | Count | Evidence |
|---|---|---|
| `-p vr-ide --test ssh_e2e` (`kill_9_*` x2, `real_sshd_*` x4, `sec_s2_28_*`) | 7 | `vr-remote/tests/common/mod.rs:85: /usr/sbin/sshd not found` |
| `-p vr-remote --test e2e_sshd` (`e2e_sshd_master_install_kill_of_the_master_and_a_second_master`) | 1 | same message |
| `-p vr-term --test shell_integration` (bash tests) | 11 | `shell_integration.rs:58: not reached: CommandMark ... Pending`; the known local bash reds named in the brief |

## Out-of-scope noticed
- Untracked `dist` in the worktree was there before this task's first change; left alone.

## Failure cases
- Drag ends off the window: test `pointer_tests.rs::a_drag_that_ends_off_the_window_holds_no_button_and_no_pointer`; `remote_lifecycle_tests.rs` ("off the window").
- Pointer leaves during a drag: no off-window event is sent while a button is held (`vr-window` `input/mouse/tests.rs`); the I-beam during a drag is `pointer_tests.rs::a_text_drag_keeps_the_i_beam`.
- Release never reported (focus lost): `remote_lifecycle_tests.rs` focus-loss case.

## Self-review
- Correctness: ok (order of the held update and the off-window return read).
- Edge cases: ok (the failure cases above).
- Contracts: ok (no signature or event shape changed).
- Errors: ok (no new error path).
- Tests: ok (both new tests seen red under mutation).
- Maintainability: ok (field comments kept as each branch wrote them).
- Performance: ok (no new query, loop or redraw).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| Pointer and SSH-row test helpers | `pointer_tests.rs` | reused `cell`, `table`, `mouse`, `draw`, `test_app` |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the conflict block and two tests changed |
| BASE-2 | pass | no contract changed; clippy exit 0 |
| BASE-3 | pass | `red.log`: both new tests failed under mutation |
| BASE-4 | pass | Commands section above |
| BASE-5 | pass | clippy and tests through `run-heavy.sh`; no server or watcher started |
| BASE-6 | pass | one short doc line on a test; field comments kept |
| BASE-9 | pass | no new input or entry point; no secret |
| BASE-11 | pass | no stash, checkout, reset or delete of tracked files |
| BASE-14 | pass | long runs were background tasks, resumed on notification |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | notes written before the gate run |
| BASE-24 | pass | no index command; `git status` still shows `UU app.rs` |
| BASE-25 | pass | fmt exit 0, clippy exit 0 (guard plus `--locked`) |
| BASE-32 | pass | D-FIX5-1..11: no behavior changed by the resolution |
| BASE-38 | pass | formatter run in `--check` only |
| BASE-51 | pass | Experiment undo line in Commands |
| BASE-54 | pass | logs only in `qa-artifacts/FIX5-int/`; cargo used the worktree `target` |
| BASE-56 | pass | no feature or option added |
| COST-1 | pass | every heavy command through `run-heavy.sh` |
| COST-3 | pass | no sleep or polling loop |
| COST-5 | pass | all background tasks of this agent completed; nothing left running |
| COST-8 | pass | batched reads; Edit/Write for files |
| COST-16 | pass | output to log files, only summaries read |
| COST-31 | pass | Failure cases and Self-review sections |
| USER-24 "find every red in one run, fix at the root" | pass | one `--no-fail-fast` run, all 19 reds classed |
| USER-28 "check after the last edit; rerun only the failed and related set" | pass | fmt and `pointer_tests` after the last restore; no full rerun |
| USER-29 "no sleep-and-tail polling; heavy commands as background tasks" | pass | three background runs, notifications awaited |

n-a: BASE-7, COST-12, COST-14 (no commit or push; leader) · BASE-8, BASE-17 (no dependency or tool installed) · BASE-10, COST-4, COST-9 (merged into other rules) · BASE-12, BASE-13, BASE-28, BASE-31, BASE-40, BASE-41 (nothing outside the worktree and `$TEAM_WS`, no container, no outward write or credential) · BASE-15 (nothing had to be stopped) · BASE-18 (no sub-agent used) · BASE-20 (nothing removed) · BASE-21, BASE-22 (no secret or new name) · BASE-23, BASE-47, BASE-53 (no feature, value or stored state changed) · BASE-26, BASE-39, BASE-42, BASE-43, BASE-44 (no rewrite, schema, CI setting, access rule or fake) · BASE-27, BASE-30 (no shared data written) · BASE-29, BASE-33, BASE-48, BASE-49 (no browser, external system, machine state or unknown program) · BASE-34 (no step denied) · BASE-35, BASE-45, BASE-52 (leader's records; no new user request) · BASE-36 (no `apps` scope change) · BASE-37 (no defect found on the running app) · BASE-46 (runtime walk belongs to qc) · BASE-50 (verifier rule) · BASE-55 (terminal and window app; e2e suite is a plan matter) · COST-2 (the brief ordered this batch gate) · COST-6, COST-7 (no audit or browser) · COST-10, COST-11, COST-26 (the brief asks for the whole suite as the batch gate; no e2e command run) · COST-13 (no throwaway script) · COST-15 (no snapshot regenerated) · COST-17 (no image conflict) · COST-18 (suite run to the end; reds are a few known environment tests) · COST-19, COST-20, COST-21, COST-24, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (qc, reviewer or leader rules) · COST-22, COST-27, COST-29 (leader's merge and sign-off steps) · COST-23, COST-25 (no long case loop or load generator) · COST-28 (no flake seen) · COST-37, COST-38, COST-39 (shared build used as set up; gate run as briefed; `run-heavy` named no leaked process)

## Gate 2 (final merge)

- Head: `e14b85d0d77aef4b46c2009a68b9177283b4d29e` (`team/fix5-int`, merge of `team/fix5-save`); no tracked change in the worktree. Logs in `qa-artifacts/FIX5-int/gate2/`.
- Result: no real red and no flaky test; 19 environment reds, the same set and messages as the first gate.

| Command | Result line |
|---|---|
| `cargo fmt --all --check` | exit 0 |
| `run-heavy.sh cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0, `Finished dev profile` |
| `env -u COLORTERM run-heavy.sh cargo test --workspace --locked --no-fail-fast -- --skip remote_guard_` | exit 101, 4086 passed, 19 failed, 28 ignored |
| `run-heavy.sh cargo test -p vr-ide --locked --test remote_guard` | exit 0, `test result: ok. 36 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 737.74s` |
| `run-heavy.sh cargo build --release -p vr-ide --locked` | exit 0, `Finished release profile [optimized] in 5m 13s` |

| Red | Count | Class | Evidence |
|---|---|---|---|
| `-p vr-ide --test ssh_e2e` (`kill_9_*` x2, `real_sshd_*` x4, `sec_s2_28_*`) | 7 | environment | `vr-remote/tests/common/mod.rs:85`: `/usr/sbin/sshd not found` |
| `-p vr-remote --test e2e_sshd` | 1 | environment | same message |
| `-p vr-term --test shell_integration` (bash tests) | 11 | environment | `shell_integration.rs:58`: `not reached: [CommandMark { .. state: Pending ..` |

- Binary: `/home/rainy/DEV/vr-ide/.worktrees/fix5-int/target/release/vr-ide` (36235384 bytes, sha256 `897730c62d2fc1c4210bb9a01a9aefaee66c8c4865d3376ab67dd677ca1237c5`).
- Version: 0.3.1 (`Cargo.toml`; the binary embeds `vr-ide-askpass/1/0.3.1`). The CLI has no `--version` flag (`cli.rs`): `vr-ide --version` prints `path does not exist: <cwd>/--version` and exits 2.
