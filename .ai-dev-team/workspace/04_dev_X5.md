# X5 — Welcome: SSH hosts, Connect SSH, tip line, keyboard list

Worktree `/home/vu-dev/DEV/vr-ide/.worktrees/x5` (branch `team/x5` from `team/ux4`, a1b01d59). Not committed.

## What changed
- `ui/welcome.rs`: new SSH section after WORKSPACES (`name  user@host[:port]`, `●` accent for a connected host, up to 5 lines, `+N more` on the label); `Connect SSH…` button beside `+ Add workspace` (same row while both fit, wrapped under it when not); tip line before SYSTEM; keyboard selection drawn as the button colours across the line; `WelcomeHit::{Ssh(ConnId), ConnectSsh}`.
- `commands/welcome_ws.rs`: `SshEntry`, `ssh_entries`, `host_text`, `selection`, `handle_key` (up/down/enter), `open_ssh`, `connect_ssh`.
- `app.rs`: `welcome_sel`, `tip_seed` (`launch_seed`), click arms, key hook before the editor's built-in keys.
- i18n en + vi: `welcome.connect_ssh`, `section_ssh`, `tip`, `tip_*`. `docs/usage.md`: "SSH hosts and tips", "Moving with the keyboard".

## Decisions
- D? (X5): the host record is the saved-connection list the explorer SSH section already holds (`app.explorer.ssh`, name order); no new store. Nothing records last-used time, so the list is "saved hosts", not recency-ordered.
- D? (X5): Connect SSH… runs the existing add-connection request (`SshRequest::Add`, same store-refused guard as the explorer row); shown only without a folder, as is `+ Add workspace` (D-UX4-9) and only when the SSH section exists.
- D? (X5): tip rotates per launch (seed = start time in seconds; fixed 0 in tests), no timer, no redraw. Tips are 6 commands (`find.open`, `nav.goto_line`, `explorer.reveal`, `terminal.full_screen`, `edit.toggle_comment`, `editor.toggle_blame`); each key comes from `App::display_key`; a command with no key is skipped, no key at all means no tip line. The tip is the first thing dropped when rows run out.
- D? (X5): D-UX4-15 overflow: lists scroll under the keyboard selection (window follows the selected line); "+N more" stays a count. Keys: up/down/enter handled in `welcome_ws::handle_key` only when the editor has focus, the welcome is shown and no modifier is held; nothing added to the keymap. First Down selects the first line, first Up the last; nothing is highlighted until a key is pressed. Selection spans workspaces then hosts; Enter on the open workspace gives the "already open" notice.
- D? (X5): section label is "SSH" (en and vi); "SSH HOSTS" broke an unrelated explorer test that probes for the word HOST.
- Sections still drop whole when rows run out (START and the monitor win), so at 40x12 the hosts are not drawn; the keys still walk the full list (index based) and the window shows the selection once rows allow.

## Tests added (welcome_tests.rs)
`the_welcome_lists_saved_ssh_hosts_one_per_line`, `no_saved_hosts_means_no_ssh_section`, `a_host_line_shows_user_and_a_non_default_port`, `a_long_host_is_cut_from_the_left_at_every_size`, `a_click_on_a_host_asks_to_connect_and_a_gone_host_does_nothing`, `connect_ssh_sits_beside_add_workspace_and_opens_the_form_request`, `connect_ssh_wraps_under_add_workspace_in_a_narrow_pane`, `the_tip_reads_its_key_from_the_keymap`, `up_down_and_enter_walk_workspaces_then_hosts_and_scroll_past_the_window`, `enter_without_a_selection_and_the_keys_with_nothing_listed_are_left_alone`, `welcome_with_hosts_snapshots`, `welcome_with_hosts_vi_snapshots`.
Red proof: first run of `a_long_host_is_cut…` and of the existing explorer probe test failed before the label/assertion fixes (real failures, fixed); new snapshots were absent (failed) before acceptance.

## Snapshots
New: `welcome_hosts_{80x24,120x40,40x12}`, `welcome_hosts_vi_{80x24,40x12}`. Changed (tip line added, blank rows shift): welcome_120x40, welcome_200x60, welcome_legacy_keyboard_120x40, welcome_no_folder_{80x24,120x40,200x60}, i18n welcome_vi_120x40, welcome_no_folder_vi_80x24, render_empty_project_80x24, render_slash_error_{80x24,120x40}, remote_file_link_prompt_vi_80x24, render_terminal_panel_{120x40,40x12}, render_terminal_panel_right_{80x24,120x40}, render_terminal_panel_right_editor_80x24, render_exited_terminal_40x12, render_palette_terminal_commands_80x24, terminal_tab_bar_normal_120x40.

## Run
`cargo check --workspace --all-targets` clean. `cargo test -p vr-ide`: lib 1829 passed, 0 failed; integration binaries ok except 6 real-sshd tests (`kill_9_of_vr_ide_tui…`, `real_sshd_*`, `sec_s2_28_canary_sweep…`) which need a real sshd in this environment: not-run/failed for environment, not touched by this change.

## USER-22 grep
Nothing removed by this task; no names retired.

## Self-review
- Draw reads only app state (ws_list, explorer.ssh, registry port); no file access.
- A click carries the ConnId; a host removed since the draw does nothing (test).
- Keys: only unmodified up/down/enter, only with the welcome visible and editor focus.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to welcome, welcome_ws, app hooks, i18n, docs, tests |
| BASE-6 | pass | comments describe behaviour only |
| BASE-14 | pass | cargo runs were background tasks |
| BASE-38 | pass | rustfmt only on the three changed Rust files |
| BASE-51 | pass | no mutation experiments |
| BASE-54 | pass | builds only in `$TEAM_WS/qa-artifacts/X5/` |
| COST-5 | pass | nothing left running |
| COST-15 | pass | snapshots regenerated once after the code was final; names listed above |
| REAL-4 | pass | lines show real saved hosts and a real key from the keymap |
| EASE-5 | pass | a gone host or a refused store does nothing or gives a plain notice |
| GOLDEN-1 | pass | tests `a_click_on_a_host_asks_to_connect_and_a_gone_host_does_nothing`, `up_down_and_enter_walk_workspaces_then_hosts_and_scroll_past_the_window` |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | pass | no key added; the tip reads keys from the keymap (`the_tip_reads_its_key_from_the_keymap`) |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | the tip, the click action and Enter target are picked by code |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | only example.test hosts and generic names |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | pass | nothing removed |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | pass | `docs/usage.md` new sections |

design_taste (one accent for the open item, one dim tip line, no new chrome): pass.

n-a: BASE-2, BASE-3, BASE-4, BASE-5, BASE-7, BASE-8, BASE-9 (no dependency, data or contract change) · BASE-24, BASE-34, BASE-35 (no git, network or UA use) · COST-6, COST-26, COST-31 · all other BASE/COST/REAL/EASE/GOLDEN IDs not exercised.

## Files
crates/vr-ide/src/app.rs
crates/vr-ide/src/commands/welcome_ws.rs
crates/vr-ide/src/i18n/en.toml
crates/vr-ide/src/i18n/vi.toml
crates/vr-ide/src/snapshots/vr_ide__remote_file_tests__remote_file_link_prompt_vi_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_error_120x40.snap
crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_error_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__terminal_tab_bar_normal_120x40.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_right_tests__render_terminal_panel_right_120x40.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_right_tests__render_terminal_panel_right_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_right_tests__render_terminal_panel_right_editor_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_exited_terminal_40x12.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_palette_terminal_commands_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_terminal_panel_120x40.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_terminal_panel_40x12.snap
crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_empty_project_80x24.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_no_folder_vi_80x24.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_vi_120x40.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_120x40.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_200x60.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_legacy_keyboard_120x40.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_no_folder_120x40.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_no_folder_200x60.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_no_folder_80x24.snap
crates/vr-ide/src/ui/tests/welcome_tests.rs
crates/vr-ide/src/ui/welcome.rs
docs/usage.md
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_hosts_120x40.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_hosts_40x12.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_hosts_80x24.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_hosts_vi_40x12.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_hosts_vi_80x24.snap

DONE X5

## Fix round 1
1. Keys only reach drawn lines (major): `commands/welcome_ws.rs` `reachable_lines` (new, used by `handle_key`) counts the workspace lines only while the last draw (`app.welcome_hits`) held a workspace hit, and the host lines only while it held a host hit; nothing drawn means `handle_key` returns false. The draw keeps `line_count`/`selection` (full list) so the scroll window is unchanged.
2. User-bound keys win (minor): `handle_key` returns false when `keymap.command_for_in(focus.context(), chord)` binds the key (as the explorer branch does); doc comment updated to say so.
3. Tip drops before START (low): `ui/welcome.rs` `tip_fits` also needs START drawn (or no hints at all). Seen at 40x7 with a folder: `Tip` shown, START dropped.

Tests (`ui/tests/welcome_tests.rs`): `keys_never_reach_lines_a_short_pane_did_not_draw` (40x12 Down+Enter does nothing, then 120x40 the same keys connect host 1), `a_key_the_user_bound_is_not_taken_by_the_welcome_list`, `the_tip_gives_way_before_the_start_block` (sweep 40x4..16, folder and no folder).
Red proof (copies in `qa-artifacts/X5/`, restored and `cmp`-clean): old `line_count` in `handle_key` fails `keys_never_reach_…`; `tip_fits` without the START condition fails `the_tip_gives_…` at height 7.
Run: `cargo check --workspace --all-targets` clean; `cargo test -p vr-ide welcome` 45 passed; `snapshot` 64 + 1 passed.
Snapshots: none changed (no snapshot hits the fixed cases).
Rules: BASE-6, BASE-14, BASE-38, BASE-51, BASE-54, COST-5, COST-15, REAL-4, EASE-5, GOLDEN-1, USER-5 (no key added; user bindings win), USER-13, USER-21, USER-22 (nothing removed), USER-25 (no doc change) pass; rest n-a. Nothing left running.

## Files (round 1)
crates/vr-ide/src/commands/welcome_ws.rs
crates/vr-ide/src/ui/welcome.rs
crates/vr-ide/src/ui/tests/welcome_tests.rs

## Fix round 2
Keys reach every drawn line, with or without a click target: `ui/welcome.rs` `render` records whether it drew the workspace section and the host section in the new `App::welcome_drawn` (`app.rs`, a `Cell<(bool, bool)>`, reset at the start of each draw); `commands/welcome_ws.rs` `reachable_lines` reads it instead of the click hits. Undrawn lists stay unreachable and user-bound keys still yield (round 1 tests unchanged and green).
Tests: `the_keyboard_reaches_drawn_lines_that_have_no_click_target` (open workspace + one host: Down, Down, Enter connects), `the_keyboard_walks_hosts_that_are_all_connected`.
Red proof: with `reachable_lines` back on the click hits, the first test fails (copy in `qa-artifacts/X5/ws2.fixed`, restored, `cmp` clean).
Run: `cargo check --workspace --all-targets` clean; `welcome` 47 passed; `snapshot` 64 + 1 passed; no snapshot changed.

## Files (round 2)
crates/vr-ide/src/app.rs
crates/vr-ide/src/commands/welcome_ws.rs
crates/vr-ide/src/ui/welcome.rs
crates/vr-ide/src/ui/tests/welcome_tests.rs
