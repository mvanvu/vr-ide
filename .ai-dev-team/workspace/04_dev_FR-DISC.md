# FR-DISC notes

## What changed (worktree .worktrees/fr-disc)
- crates/vr-ide/src/commands/explorer_menu.rs: `open_ssh` adds `Disconnect` as item 2 (right after item 1) on Failed rows that keep a place; shown and enabled there only. It dispatches the existing `SshAction::Disconnect` (actions::disconnect, S7/S8 leave dialog, lifecycle::disconnect). No second disconnect path.
- crates/vr-ide/src/ssh_conn/actions.rs: the row view's `place` now comes from `registry::kept_place` (live place or the refill place), so a Failed row that kept a place without a live link is also recognised. The tree is still listed only for live sections.
- docs/remote.md: one paragraph on Disconnect for kept failed rows.
- .ai-dev-team/workspace/02_ui-spec-ssh2.md: menu table row `1b Disconnect`.
- Tests: ssh_conn/flow_tab_tests.rs `a_kept_failed_row_menu_offers_disconnect_which_ends_the_place` (offline gave up with a tab: menu is Retry, Disconnect; Disconnect closes tabs and place, row Idle, item gone afterwards); explorer_tests.rs `s1_h_row_menus` case `offline_kept` (asserts items 0/1) + 4 snapshots en/vi 80x24/160x48 (`ssh_s1h_menu_offline_kept_*`).
- registry.rs, connector.rs, secret_store.rs, lifecycle.rs untouched.

## Evidence
- Red: first run failed on the new snapshot (no snapshot yet; log qa-artifacts/FR-DISC/t1.log). Green: `cargo test -p vr-ide --lib -- ssh_conn explorer ssh_snapshots` 547 passed, 0 failed (t4.log). Clippy and rustfmt: see report.
- Note: an untracked `dist` folder exists in the worktree and is not mine.

## Reuse
Existing `SshAction::Disconnect`, `actions::disconnect`, `lifecycle::disconnect`, i18n `ssh_conn.menu_disconnect`, `registry::kept_place`.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | new tests written first; snapshot failure logged |
| BASE-16 | pass | menu item dispatches the existing Disconnect path |
| COST-26 | pass | related filter only |
| AC-9 | pass | flow test: tabs closed, place gone, no orphan |
| AC-10 | pass | Retry stays item 1 |
| USER-13 | pass | code decides when the item shows |
| USER-20 | pass | cargo via run-heavy |
| USER-21 | pass | neutral names only |

## Round 1
QC finding (BASE-3): the `place` -> `registry::kept_place` line in ssh_conn/actions.rs had no test depending on it.
- Added `a_failed_retry_place_without_a_link_offers_disconnect_in_the_row_menu` in crates/vr-ide/src/ssh_conn/lifecycle_tests.rs: a login-stop retry whose connect fails leaves a refill place with no live link; the row menu (built from the row view) has Retry, then Disconnect (enabled); Disconnect ends the place (no orphan).
- `show_section` in ssh_conn/actions.rs is now `pub(super)` so the test can build the row view (the lifecycle test world does not run the actions tick, which would reload the store).
- Green (line in place): 548 passed, 0 failed: qa-artifacts/FR-DISC/r1_green.log.
- Red (line reverted to `v.live.as_ref().map(|l| l.place)`, copy in qa-artifacts/FR-DISC/actions.rs.orig, restored with cp, cmp identical): the new test fails (lifecycle_tests.rs:1886), 547 passed 1 failed: r1_red.log.
- Clippy -D warnings clean (clippy3.log); rustfmt clean.
