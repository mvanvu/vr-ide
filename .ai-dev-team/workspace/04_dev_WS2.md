# WS2 Explorer WORKSPACES section built like SSH

Worktree `/home/vu-dev/DEV/vr-ide/.worktrees/ws2` (branch `team/ws2` from `team/ux4` 2ca7e2e0). Not committed.
Base check: `cargo check --workspace --all-targets` on the fresh worktree: Finished, exit 0.

## Survey
- Explorer rows (`commands/explorer.rs` `Explorer::rebuild`): `own_rows()` (one depth-0 row per workspace root of the window, its tree below when expanded) then `push_ssh_rows()`: SSH header (`SshRowKind::Header`, NUL-marked path, `header: true`), add row (`AddRow`, depth 1, only while there are no connections) or store error, then per connection a `Connection(id)` row (when connected it is the start folder's root row of that place's section tree, with chevron), status line, tree rows.
- The SSH section shows only when the owner set `Explorer::ssh` (`ssh_conn/actions.rs::show_section`, a window with a state folder). Section rows have their own Enter (`ssh_enter`), click (`ssh_click`), right-click menu (`explorer_menu::open` → `open_add` / `open_ssh`), take no selection (`move_cursor`, `rebuild`), no git mark (`ui/explorer.rs::row_git`). Drawing: `ui/explorer.rs::ssh_line` → `section_header` (dim bold title, `+` two cells left of the separator) and the add row (`  + Add connection`, dim).
- Without a folder and with the SSH section, the panel drew a 2-line hint ("No folder open" + blank, `Explorer::hint_rows`) above the rows.
- WS1 (5afeb840, a1b01d59) deleted `commands/explorer_ws.rs` (recent-workspace list under a WORKSPACES header in the explorer, `SshRowKind::{WsHeader, WsAddRow, Workspace}`) and moved the list to the welcome screen (`commands/welcome_ws.rs`, `ui/welcome.rs`, not touched here).
- Workspaces: the window holds ONE open workspace (`app.workspace`) with N root folders; `Explorer::roots` follows it (`sync_roots`). Welcome "+ Add workspace" runs `App::add_workspace_action` (folder picker, adds one more root; refused with a notice in a remote window via `place_allows(LOCAL_FOLDER)`). The root menu's "Add Folder to Workspace…" runs the same.
- Single-root rule today: the only root never collapses (`Explorer::collapse` guard, Left key `multi` check).

## Decisions
- D? (WS2) one open workspace per window: "each open workspace folder" = each root folder of the window's workspace; no multi-workspace engine. The roots are already the row model used by SSH connection trees (chevron, bold name, tree below), so they stay drawn by the normal row path (git tints and badges of X1 unchanged).
- D? (WS2) the WORKSPACES header and add row are drawn exactly when the SSH section is (`Explorer::ssh` set: a window with a state folder); a window without one keeps the bare tree and its "No folder open" hint, as before.
- D? (WS2) without a folder the sections replace the old 2-line hint: WORKSPACES header + `+ Add workspace` row take its two lines (`hint_rows` removed).
- D? (WS2) every workspace root collapses and expands like an SSH connection row, the only root too (the never-collapse-the-only-root guard is removed).
- D? (WS2) header text and add-row text reuse the welcome keys `welcome.section_workspaces`, `welcome.add_workspace` (same action, same words); the header menu item is a new key `explorer.menu_add_workspace`.
- D? (WS2) the header `+` is drawn dim in a remote window (Add workspace picks a folder on this disk and is refused there with the existing notice), as the SSH `+` is dim when Add is refused.

## Progress
- survey + notes written
- code: `SshRowKind::{WorkspacesHeader, WorkspacesAdd}`, `Explorer::push_workspace_rows`, Enter/click/menu → `App::add_workspace_action`, drawing in `ui/explorer.rs::ssh_line`, `hint_rows` removed, the only root collapses; i18n `explorer.menu_add_workspace`; docs/usage.md; tests in `workspaces_section_tests.rs`; `cargo check` clean

## Failure cases
- lost git tints / badges on root rows under the header: test `workspaces_section_tests.rs::rows_under_the_workspaces_header_keep_their_git_marks`
- cursor / selection on the new rows (section rows take no selection; cursor keeps its row across a section rebuild): test `workspaces_section_tests.rs::keys_walk_through_both_sections_and_selection_skips_section_rows`
- keyboard routing between sections (Home/End/Up/Down cross WORKSPACES → SSH): same test
- header + / add row / header menu open the welcome's add flow, never the SSH add: test `workspaces_section_tests.rs::the_header_and_add_row_open_the_add_workspace_picker`
- collapse / expand of a workspace root (the only root too) by Left/Right, Enter, click: test `workspaces_section_tests.rs::a_workspace_root_collapses_and_expands_like_a_connection`
- clicks hit the drawn rows now that the hint lines are gone: test `explorer_tests.rs::ssh_rows::no_folder_draws_the_workspaces_rows_above_the_ssh_section`
- stale USER-22 leftovers of the old list / hint: grep (see USER-22 row)
- snapshot drift outside the explorer: only explorer-column changes; every changed snapshot listed by name below
- window without a state folder (no sections): unchanged bare tree + "No folder open": test `workspace_ui_tests.rs::an_empty_explorer_shows_only_the_no_folder_hint`, `empty_workspace_tests.rs::an_empty_window_draws_the_welcome_screen_and_an_empty_explorer`
- n-a: background/foreground, sign-out, network loss, double submit (TUI explorer rows; a second Add click only reopens the same modal picker), server/API ownership, file writes (no write path added)
- tests fixed for the new rows: `explorer_tests.rs` (`same_path_two_sections_separate_state` finds the SSH header by kind; `ssh_rows::no_folder_draws_the_workspaces_rows_above_the_ssh_section` replaces the hint test; `s1_d_no_folder_open` asserts the WORKSPACES header; `s1_i_error_states` status-line index 5→6), `workspace_ui_tests.rs::explorer_shows_one_expandable_node_per_root` (one root now collapses), `session.rs::show_ssh_at_start` calls `ssh_conn::actions::show_section` (made `pub(crate)`) so A11 lands on the SSH header, not the new first row
- `commands/mod.rs`: `cargo fmt --all --check` failed on the base (`pub mod welcome_ws;` out of order); rustfmt on that file only, so the guard's fmt part passes
- red proof: done (below); snapshots accepted (below); final related run done (below)

## Files
crates/vr-ide/src/commands/explorer.rs
crates/vr-ide/src/commands/explorer_menu.rs
crates/vr-ide/src/commands/explorer_ssh.rs
crates/vr-ide/src/commands/mod.rs
crates/vr-ide/src/ssh_conn/actions.rs
crates/vr-ide/src/session.rs
crates/vr-ide/src/ui/explorer.rs
crates/vr-ide/src/i18n/en.toml
crates/vr-ide/src/i18n/vi.toml
crates/vr-ide/src/lib.rs
crates/vr-ide/src/explorer_tests.rs
crates/vr-ide/src/workspace_ui_tests.rs
crates/vr-ide/src/workspaces_section_tests.rs (new)
docs/usage.md
crates/vr-ide/src/snapshots/ — 116 changed + 8 new `.snap` files (names below)
(team file, main tree: .ai-dev-team/capabilities.md one line; this notes file)

## Tests added
`workspaces_section_tests.rs`: `workspaces_section_snapshots` (none / one workspace, en + vi, 80x24 + 120x40), `the_header_and_add_row_open_the_add_workspace_picker`, `a_workspace_root_collapses_and_expands_like_a_connection`, `keys_walk_through_both_sections_and_selection_skips_section_rows`, `rows_under_the_workspaces_header_keep_their_git_marks`; `explorer_tests.rs::ssh_rows::no_folder_draws_the_workspaces_rows_above_the_ssh_section` (replaces `hint_rows_with_only_the_ssh_section`).

## Red proof (copies in $TEAM_WS/qa-artifacts/WS2/*.orig, restored with cp, `cmp` ok)
- Round 1 mutations: header Enter/click → `ssh_add`; only-root collapse guard back; `row_git` none while the sections show. `cargo test -p vr-ide --lib -- workspaces_section_tests explorer_shows_one_expandable_node_per_root`: `a_workspace_root_collapses…` FAILED (`["[WORKSPACES]","shop","  src"]` vs `[…,"[SSH]"]`), `the_header_and_add_row_open…` FAILED (line 186, no picker), `rows_under_the_workspaces_header_keep_their_git_marks` FAILED (`" "` vs `"●"`), `explorer_shows_one_expandable_node_per_root` FAILED.
- Round 2 mutation: roots pushed before the WORKSPACES header. `keys_walk_through_both_sections…` FAILED (`None` vs `Some(WorkspacesHeader)`).
- Restored: `restored`, `restored2` printed after `cmp`.

## Commands run + result
- `run-heavy.sh cargo check --workspace --all-targets` (worktree manifest): `Finished`, no warnings.
- `cargo fmt --all --check`: exit 0 (after the mod.rs fix).
- `run-heavy.sh cargo test -p vr-ide -- explorer workspace snapshot remote_guard session ssh i18n welcome` (full log $TEAM_WS/qa-artifacts/WS2/final.log):
  - lib: `test result: ok. 918 passed; 0 failed; 3 ignored; 948 filtered out`
  - tests/remote_guard.rs: `test result: ok. 36 passed; 0 failed; 1 ignored`
  - tests/ssh_e2e.rs: 5 FAILED, not-run (environment): `no built helper at …/dist/server/x86_64-unknown-linux-musl/vr-server … run scripts/build-server.sh first` — the real-sshd cases need the musl helper build, absent in this worktree; untouched by this task.
- Snapshot drift check (read-only script over old vs new `.snap`): every changed line differs only in the explorer column; the row-menu snapshots (`s1h_menu_*`, `s2_enter_menu_*`) also move their popup one line down with their row. Accepted by renaming `.snap.new` → `.snap` (`cargo insta` is not installed here).

## Snapshots changed (why: WORKSPACES header row added above the tree / replaces the no-folder hint; popups follow their row)
- new: `workspaces_section_tests__workspaces_{none,one}_{en,vi}_{80x24,120x40}` (8)
- `explorer_tests__ssh_snapshots__ssh_*` en/vi × 80x24/160x48: s1ab_mixed, s1_busy, s1c_empty, s1d_none, s1d_with_conns, s1e_offline, s1e_reconnecting, s1f_folder_error, s1g_restored, s1h_menu_auth_failed, s1h_menu_connected, s1h_menu_host_key_changed, s1h_menu_offline_kept, s1i_mismatch_password, s1i_host_key_changed, s1i_host_key_check_failed, s1i_needs_input, s1i_not_supported, s1k_link, s1k_too_large, s2_collapsed, s2_cursor_on_connection, s2_cursor_on_header, s2_enter_menu (96)
- `terminal_full_tests__ssh_*` en/vi × 80x24/160x48: first_line_strip, long_name_strip, lost_strip, starting_strip, strip (20) — only their explorer column

## USER-22 grep (worktree, code/docs/i18n/tests)
`hint_rows|explorer_ws\b|WsHeader|WsAddRow|is_ws\b|push_ws_rows|set_ws\b|explorer.add_one` → zero hits outside `ui/welcome.rs` (its own unrelated `hint_rows` for the welcome key hints) and old team notes under `.ai-dev-team/` (history files). `No folder open` text in the explorer remains only for a window without sections (test `an_empty_explorer_shows_only_the_no_folder_hint`).

## Self-review
- Section rows reuse the SSH row model: NUL-marked paths, no selection, no git mark, own Enter/click/menu; roots are ordinary rows so X1 tints/badges and the missing mark stay (test).
- The cursor keeps its row across section rebuilds (keyed by place/header/path); A11 still lands on the SSH header at start.
- Removing the only-root guard: multi-root code already handles a collapsed root; ensure_loaded expands every root at load.
- Remote window: the header `+` is dim and the menu item disabled; Enter/click reach `add_workspace_action`, whose `place_allows` gives the existing notice.
- Out of scope noticed: none besides the base fmt issue fixed in `commands/mod.rs`.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to explorer section code, A11 cursor fix, i18n key, docs, tests, snapshots (## Files); `commands/mod.rs` only for the guard's fmt check |
| BASE-3 | pass | red proof rounds 1–2 above |
| BASE-4 | pass | trimmed outputs under Commands run |
| BASE-5 | pass | cargo check/test through `run-heavy.sh` |
| BASE-6 | pass | comments say what code does (diff); no history |
| BASE-14 | pass | long runs were background tasks; no polling loops |
| BASE-15 | pass | no process stopped; none started besides own cargo runs |
| BASE-16 | pass | reused `add_workspace_action`, `section_header`, `ssh_row`, welcome i18n keys; capabilities.md line added |
| BASE-19 | pass | notes created before the first edit, progress lines added |
| BASE-20 | pass | `hint_rows` removed after grep of every use (USER-22 grep) |
| BASE-23 | pass | header add reached by click, Enter, menu — all tested |
| BASE-32 | pass | D-UX3-8 dirs bold only (roots unchanged); D-UX4-9 save code not brought back; D-UX4-23 order WORKSPACES then SSH (snapshots) |
| BASE-38 | pass | rustfmt on changed files only (+ commands/mod.rs for the base fmt failure, listed) |
| BASE-51 | pass | mutations undone from copies, `cmp` ok |
| BASE-54 | pass | builds in `$TEAM_WS/qa-artifacts/WS2/target` |
| BASE-56 | pass | no option or abstraction beyond the two row kinds and one menu |
| COST-1 | pass | heavy runs wrapped |
| COST-3 | pass | no sleep loops |
| COST-5 | pass | nothing left running |
| COST-8 | pass | batched reads/edits |
| COST-10 | pass | related filters incl. session/ssh/i18n/welcome/snapshot/remote_guard |
| COST-15 | pass | snapshots regenerated once after final code (s1_i completed in one forced run), listed |
| COST-16 | pass | final outputs pasted here |
| COST-26 | pass | related tests only |
| COST-31 | pass | ## Failure cases and ## Self-review present |
| COST-37 | pass | one shared CARGO_TARGET_DIR for check and tests |
| REAL-3 | pass | nvim-like density: header + rows, no extra lines (snapshots) |
| REAL-4 | pass | dim title, text `+`, no new colours (ui/explorer.rs) |
| REAL-6 | pass | copy reuses welcome words "WORKSPACES", "+ Add workspace" |
| EASE-1 | pass | Add workspace one click from the explorer; fold a folder by click/Left |
| EASE-3 | pass | one action per header (`+`) as SSH |
| GOLDEN-1 | pass | every changed snapshot listed with the reason above |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | pass | no key added; Enter/Left/Right reuse the explorer's existing keys |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | section shown / add row / enabled state decided in code (`push_workspace_rows`, `open_add_workspace`) |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | generic names only (shop, web-prod, host.example) |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | pass | USER-22 grep above: zero hits |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | pass | docs/usage.md two new lines in "Workspace (several folders)", one changed line |

design_taste: pass — no accent added; header in dim tone; the hint's two lines reused by header + add row

n-a: BASE-2, BASE-8, BASE-9 (no contract, dependency or security boundary change) · BASE-7, BASE-24 (no commit, no git index command) · BASE-11, BASE-12, BASE-13 (shared tree untouched, no other repo, nothing deleted untracked) · BASE-17, BASE-18 (no install, no sub-agents) · BASE-21, BASE-22 (no secrets, no new names of that kind) · BASE-25 (guard runs at the batch gate, brief line 13; `cargo fmt --all --check` exit 0 here, clippy left to the gate) · BASE-26 to BASE-31, BASE-33 to BASE-37, BASE-39 to BASE-50, BASE-52, BASE-53, BASE-55 (no rewrite, shared data, browser, containers, schema, outward writes, credentials, runtime repro, spec criteria, e2e suite or verifier role in this task) · COST-2, COST-6, COST-7, COST-11 to COST-14, COST-17 to COST-25, COST-27 to COST-30, COST-32 to COST-36, COST-38 to COST-40 (leader/qc roles, no audit, browser, e2e, CI, load or batch-gate duties here) · REAL-1, REAL-2, REAL-5, REAL-7 to REAL-13 (no UI spec per USER-3, no icons, motion, scrollbars, images or optional content added) · EASE-2, EASE-4, EASE-5 (no UI spec steps table per USER-3, no input to validate, new-user walk is qc's)

unverified: none — tree compiled and related tests run after the last code edit.
HANDOVER WS2 — left: run `$TEAM_BIN/rule-checks.sh notes-table $TEAM_WS/04_dev_WS2.md` and fix its findings, then report `DONE WS2`.

## Quick pass 1
Findings: the cursor landed on the WORKSPACES header when no previous row could be kept (review minor; QC observation after ctrl+e).

### Files (quick pass 1)
- crates/vr-ide/src/commands/explorer.rs
- crates/vr-ide/src/workspaces_section_tests.rs

Fix: `leave_section_row` moves a cursor on a section row to the first non-section row (the open folder's root) when a folder is open; called from `rebuild` when no previous row was kept, and after the first load in `ensure_loaded`. No folder open: unchanged.

Tests added: `the_cursor_falls_back_to_the_folder_root_not_a_section_row`, `focusing_the_explorer_starts_on_the_folder_root`.
Red proof: with explorer.rs restored to 92a68a70 both failed; with the fix `cargo test -p vr-ide workspaces_section` 7 passed, `cargo test -p vr-ide explorer` 206 passed. Fixed file restored from copy, `cmp` ok. Snapshots changed: none.

Rule compliance: the WS2 table above still applies; this pass changes explorer.rs and workspaces_section_tests.rs only.
DONE WS2-QP1
