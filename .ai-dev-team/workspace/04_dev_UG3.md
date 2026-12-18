# UG3 — ssh_e2e reds on master c79b7d4c (bug mode)

Worktree `.worktrees/ug3` (team/ug3 from master c79b7d4c).

## Reproduce
Gate log `qa-artifacts/GATE-UX4/test.log`: 5 failures in `crates/vr-ide/tests/ssh_e2e.rs`. Two separate causes.

### Cause 1 — stale helper build in the main tree's `dist/server` (environment)
- 3 cases (`real_sshd_unknown_host_key_asks_and_changed_key_blocks`, `real_sshd_unknown_host_key_asks_with_verify_host_key_dns`, `sec_s2_28_canary_sweep_add_test_connect_drop_reconnect_disconnect_remove`) failed with `ConnectError::Proto { server: 3 }`.
- The helper protocol is fine: `vr_proto::PROTO` is 3 and the helper reports 3. The session check in `crates/vr-remote/src/session.rs` (Welcome) refuses when `proto != PROTO` **or** `Welcome.server != expect_server`; the error carries only the proto number, so the message names "protocol 3" although the mismatch is the version string.
- `dist/server/` in the main tree (git-ignored, read by `common::built` via `CARGO_MANIFEST_DIR/../../dist/server`) was built 2026-12-10 16:58, when the workspace version was 0.1.0 (commit a2ae8425). The workspace is 0.3.0 since 20f2918b (2026-12-16), so every commit since then — including master before UX4 (95e8819b) — fails these cases against that build. Not a UX4 defect, not a code/protocol defect, and the committed `server-release.toml` (v0.3.0) is not involved (dist manifest wins in a dev checkout).
- Proof: `scripts/build-server.sh` run in this worktree (CARGO_TARGET_DIR under qa-artifacts/UG3) wrote a fresh `dist/server` (worktree-local, ignored); all 3 cases pass with it.
- Step for the leader / gate: run `scripts/build-server.sh` in the main tree (or wherever the gate runs) before `cargo test --workspace`. No code change for this cause.

### Cause 2 — kill-9 cases click the welcome page's host line (test race, product unaffected)
- `kill_9_of_vr_ide_tui_while_asking_…` and `…_while_connected_…` failed with no ssh process at all; screen shows `srv-kill` idle.
- Reproduced alone (`-- kill_9`): one or both fail per run. A debug print (file backed up, restored, `cmp` identical) showed the test found `srv-kill` at (26, 14): the **welcome page's SSH host line** (added in UX4, commit 847fbd72), drawn before ctrl+e has opened the explorer. The test then clicked those coordinates after the explorer appeared and the welcome page shifted right, hitting nothing.
- Fix: the lookup takes only the explorer row (a line that starts with the `▸`/`▾` disclosure arrow, i.e. `▸ ○ srv-kill`). Assertions unchanged: the master/askpass/helper readiness check and the 2 s no-leftover check stay exactly as before.

## Files
crates/vr-ide/tests/ssh_e2e.rs

## Tests added
None; existing `kill_9_of_vr_ide_tui_while_asking_leaves_no_ssh_within_2_s` and `kill_9_of_vr_ide_tui_while_connected_leaves_no_ssh_within_2_s` now target the intended row.

## Red proof
- Before: `qa-artifacts/UG3/ssh_e2e.log` (fresh helper, old test): 13 passed, 2 failed (both kill-9); `qa-artifacts/UG3/kill9.log`, `kill9-dbg.log` (debug: `UG3DBG at (26, 14)` with the welcome page on screen, no explorer).
- After: `qa-artifacts/UG3/ssh_e2e-final.log`: `test result: ok. 15 passed; 0 failed`.

## Snapshots changed
None.

## Self-review
- No assertion weakened, nothing skipped, no `VR_REMOTE_E2E_SKIP`.
- Host-key and kill-9 cleanup checks untouched; only the row lookup changed.
- Follow-up suggestion (not done, out of scope): `ConnectError::Proto` message says "protocol N" when the helper's version string differs; a version-mismatch wording would have pointed straight at the stale build.
- D? (UG3): stale `dist/server` treated as environment; fix is a rebuild, not code.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | one test file changed, inside the row's scope |
| BASE-3 | pass | Red proof |
| BASE-4 | pass | Red proof logs |
| BASE-5 | pass | cargo only via run-heavy.sh |
| BASE-6 | pass | comment describes which row is clicked |
| BASE-7 | pass | no commit |
| BASE-14 | pass | long runs went to background, read once |
| BASE-24 | pass | no git add/rm/stash/checkout |
| BASE-25 | pass | ssh_e2e 15/15 green |
| BASE-38 | pass | rustfmt --check on the changed file only, clean |
| BASE-51 | pass | ssh_e2e.rs.orig copy, debug line undone, `cmp` identical |
| BASE-54 | pass | builds and logs under qa-artifacts/UG3 |
| COST-1 | pass | run-heavy.sh |
| COST-5 | pass | nothing left running |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | no decision moved to the model |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | no names added |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | n-a | no key changed |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | n-a | nothing removed |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | n-a | no docs change |

n-a: BASE-8 (no dependency change) · BASE-11, BASE-12, BASE-13 (worktree given) · BASE-32 (no design decision) · BASE-34 (no network) · COST-15 (no snapshots)

DONE UG3
