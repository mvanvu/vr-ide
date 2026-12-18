# FU2 Two explorer defects (reveal wait across a reconnect; new folder when the explorer was never shown)
Mode: bug fix. Base de493e56, worktree .worktrees/fu2 (team/fu2). USER-20 (amended): one queued `cargo check --workspace --all-targets`; red/green by reading, tests run at the batch gate.

## Progress
- notes started before the first edit
- root causes traced (below)

## Root causes
1. `auto_reveal` (crates/vr-ide/src/commands/explorer.rs): a place that goes offline makes `sync_places` clear the section's `pending`; the next loop turn sees the wait folder open but not pending, clears `reveal_wait` and reruns `reveal_quiet`, which returns at once because the place is not live. `revealed` still names the file, so after the reconnect every turn returns at `revealed == at` with no wait: the file is never revealed.
2. `created()` with a new folder when the explorer was never shown (or was hidden): `auto_reveal` keeps `revealed = None` while the panel is hidden. `take_side_column` shows it and the new folder is selected, but the next loop turn (`App::tick` -> `auto_reveal`) sees a "newly shown" panel and reveals the active file, moving the cursor off the new folder. Once the explorer had been shown with the same file active, `revealed` already named that file and nothing moved. The existing test `new_folder_made_while_the_list_is_shown_takes_the_column_back` checks the cursor before any tick, so it never saw this.

## Failure cases
- SSH reconnect while the reveal waits on a late listing (the place drops, is live again, folders read afresh): test crates/vr-ide/src/remote_explorer_tests.rs::remote_explorer_auto_reveal_waiting_on_a_listing_survives_a_reconnect
- a file made active (panel shown again) while its place is offline: test remote_explorer_tests.rs::remote_explorer_auto_reveal_of_a_file_made_active_offline_waits_for_the_reconnect
- async tree loads: the wait still holds while the listing is pending and goes on once it lands: existing remote_explorer_auto_reveal_selects_the_file_once_a_late_listing_arrives (must stay green); after the reconnect both new tests wait for the async re-read (`wait_for … main.rs`)
- wait still cleared on folder closed by hand: existing remote_explorer_auto_reveal_leaves_a_folder_closed_by_hand_while_its_listing_was_late (unchanged path: `!open` clears before the live check); offline + closed by hand: same `!open` branch (by reading)
- wait cleared on file change: else-branch unchanged (sets `reveal_wait = None` before the live check); a_folder_closed_by_hand_stays_closed_while_the_same_file_is_active stays green
- unreadable folder after the reconnect: not pending, place live -> cleared, one `reveal_quiet` returns None (as before; by reading)
- root/workspace removal while offline: `tree_of` None (place gone) or root not in `expanded` -> `!open` -> cleared (by reading)
- focus after late answers / new folder when the explorer was never shown: test crates/vr-ide/src/explorer_tree_tests.rs::a_new_folder_made_with_the_explorer_never_shown_keeps_the_cursor (three loop turns after; a later file is still revealed); SSH late answer path: `created()` is the one place for local and late SSH answers, ssh_late_new_folder_leaves_the_keys_where_the_user_types and ssh_late_new_folder_moves_the_saved_list_focus_to_the_explorer must stay green (focus logic not touched)
- EASE-4 / D-UX4-16: `take_side_column`, `keys_unmoved` and the focus branch of `created()` are unchanged; only `revealed`/`reveal_wait` are set. Tests new_folder_made_while_the_list_is_shown_takes_the_column_back, keys_never_reach_a_hidden_changes_list stay green
- D-UX4-30 (symlinks not compacted): n-a, no tree/compact code touched
- app background, sign-out, double submit, growing queues, server/API, files and shared data: n-a (UI-thread state only, one Option<PathBuf> reused, no write path)

## What changed
- `crates/vr-ide/src/commands/explorer.rs`
  - `auto_reveal`: while the wait folder is still open and the place is not live (`reveal_live` false), the wait is kept and the turn returns (nothing read, nothing selected). When a reveal starts (new active file or panel shown again) on an offline place, `reveal_wait` is set to the file's root (`root_for`), so it carries on once the place's folders are read afresh. The other clear paths are unchanged.
  - new `active_file(app)` (active tab's file + place) and `reveal_live(app, place)` (the old inline `live` expression).
  - `created()` for a folder: `revealed` is set to the active file and `reveal_wait` cleared after the new folder is selected, so the next loop turn does not reveal the open file over it.
- `crates/vr-ide/src/explorer_tree_tests.rs`: 1 test; `crates/vr-ide/src/remote_explorer_tests.rs`: 2 tests.
- Reading taken (user away): "the wait survives a reconnect" — the wait is kept on its folder while offline; a reveal that starts while offline waits on the root. Recommended reading per the brief.

## New states
- `reveal_wait` may now hold a folder of an offline place, or the file's root (no new field). Quit: dropped with the window. Esc/cancel: n-a (no prompt). File change: cleared (else-branch). Panel hidden: `revealed = None`, restarted when shown. Folder closed by hand: cleared. Place removed: `tree_of` None -> cleared. Link given up: section not live -> the wait holds until Retry (Retry reads afresh). A reconnect that never lists (hung): waits on `is_pending` as before, nothing read meanwhile, no busy loop (each turn is two set lookups). Error answer: not pending -> cleared after one quiet rerun.
- `created()` setting `revealed`: only for a folder; a later active-file change reveals as usual (test's last step).

## Red proof (by reading, against de493e56)
- `a_new_folder_made_with_the_explorer_never_shown_keeps_the_cursor`: base `created()` leaves `revealed = None` (the hidden panel cleared it on the first tick); the next `tick` -> `auto_reveal` takes the else-branch and `reveal_quiet` selects docs/guide.md -> the second `assert_eq!(cursor, row_at(made))` fails.
- `remote_explorer_auto_reveal_waiting_on_a_listing_survives_a_reconnect`: base `auto_reveal` after the drop: open, not pending -> `reveal_wait = None` -> `assert_eq!(reveal_wait, Some(src))` fails (and past it, after the reconnect `revealed == at` with no wait returns: the final `current() == file` fails).
- `remote_explorer_auto_reveal_of_a_file_made_active_offline_waits_for_the_reconnect`: base else-branch sets `reveal_wait = None`, then `!live` returns -> `assert_eq!(reveal_wait, Some(root))` fails.
Green by reading: each traced through the new code above.

## Tests for the gate
- explorer_tree_tests.rs::a_new_folder_made_with_the_explorer_never_shown_keeps_the_cursor — defect 2
- remote_explorer_tests.rs::remote_explorer_auto_reveal_waiting_on_a_listing_survives_a_reconnect — defect 1
- remote_explorer_tests.rs::remote_explorer_auto_reveal_of_a_file_made_active_offline_waits_for_the_reconnect — defect 1, reveal started offline
- must stay green: every `auto_reveal` test in explorer_tree_tests.rs and remote_explorer_tests.rs, changes_tests.rs new_folder_* / ssh_late_new_folder_* / keys_never_reach_a_hidden_changes_list

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| live check of a place | auto_reveal inline expression | moved to `reveal_live`, one caller set |
| root of a path | `root_for` | reused |
| offline/online in a test | remote_explorer_tests.rs (`SshState::Disconnected` in dropped_place_dialog), `reveal_on_a_held_link` | reused, state swapped back with `mem::replace` |
| new folder in a test | changes_tests.rs `new_folder` (answer_new) | same call inline |

## Self-review
- The waiting branch keeps its order: `!open` clears first, so a closed folder is never re-opened on reconnect.
- A wait on the root: on reconnect `sync_places` re-expands roots and `expanded` folders (first read); root not pending -> quiet rerun walks to the file.
- Primary place is always live: behaviour there unchanged.

## Commands run + result
- `rustfmt --edition 2024` on the 3 changed files, then `--check` -> `check=0`; `git status --short` lists only those 3 files
- `( cd .worktrees/fu2 && $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets )`, `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FU2/target`, background, log read once: `Finished dev profile [unoptimized + debuginfo] target(s) in 1m 36s`, no warning, `CHECK=0` (qa-artifacts/FU2/check.log)
- no other cargo command (USER-20 amended); tests wait for the batch gate

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only commands/explorer.rs and its two test files; app.rs, changes.rs, ui/explorer.rs untouched |
| BASE-2 | pass | no contract change |
| BASE-3 | pass | 3 tests, red by reading (Red proof) |
| BASE-4 | pass | trimmed outputs under Commands run |
| BASE-5 | pass | cargo only through run-heavy.sh |
| BASE-6 | pass | English comments describing behaviour only |
| BASE-14 | pass | check ran as a background task, log read once |
| BASE-15 | pass | no process stopped |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | notes created before the first edit |
| BASE-20 | pass | nothing removed; the inline `live` expression moved to `reveal_live` (one caller site) |
| BASE-22 | pass | `active_file`, `reveal_live` follow local naming |
| BASE-23 | pass | local and late SSH new-folder answers both go through `created()`; both reveal starts (new file, panel shown) go through the else-branch |
| BASE-24 | pass | no git add/commit/stash |
| BASE-25 | pass | rustfmt --check on changed files; the cargo guard waits for the batch gate (USER-20) |
| BASE-32 | pass | D-UX4-16 and EASE-4 kept: `take_side_column` and the focus branch of `created()` unchanged; D-UX4-30 untouched |
| BASE-35 | pass | USER rows below |
| BASE-37 | pass | defects replayed through `App::tick` (defect 2) and `sync_places` + `auto_reveal` over the SSH testkit (defect 1) |
| BASE-38 | pass | rustfmt on the 3 changed files only |
| BASE-46 | pass | compile proven by check.log on the final code; green waits for the batch gate |
| BASE-51 | pass | no mutation made (red proof by reading) |
| BASE-54 | pass | target and log under qa-artifacts/FU2 |
| BASE-56 | pass | two small helpers, one extra condition, one assignment pair in `created()` |
| COST-1 | pass | run-heavy.sh for the check |
| COST-3 | pass | background task, no polling |
| COST-5 | pass | the check task ended (exit 0); nothing left running |
| COST-8 | pass | Edit tool, reads batched |
| COST-10 | pass | related set listed under Tests for the gate |
| COST-16 | pass | trimmed outputs only |
| COST-26 | pass | no suite run |
| COST-31 | pass | Failure cases, New states, Self-review written |
| COST-38 | pass | only the profile check ran; tests listed under Tests for the gate |
| USER-20 "each task may run ONE queued compile check (`cargo check --workspace --all-targets` through run-heavy, no tests, no link); no other cargo command per task; the single build + test gate per batch is unchanged." | pass | one check (check.log), nothing else |

n-a: BASE-7 (no commit) · BASE-8, BASE-17, BASE-28 (no dependency change) · BASE-9 (no output encoding touched) · BASE-10 (no run) · BASE-11, BASE-12, BASE-13, BASE-50 (own worktree only) · BASE-18 (no sub-agents) · BASE-21, BASE-41 (no secrets) · BASE-26 (no rewrite) · BASE-27, BASE-30 (temp fixtures) · BASE-29, BASE-40 (no browser, no outward writes) · BASE-31, BASE-33 (no containers) · BASE-34 (no step denied) · BASE-36 (single app) · BASE-39 (no schema) · BASE-42, BASE-55 (no new runner) · BASE-43 (no access change) · BASE-44 (fakes unchanged) · BASE-45 (no AC-n) · BASE-47, BASE-53 (no stored value) · BASE-48, BASE-49 (no external state) · BASE-52 (leader rule)
n-a: COST-2, COST-27, COST-29, COST-30, COST-33, COST-34, COST-35, COST-36, COST-40 (leader / reviewer rules) · COST-4, COST-18, COST-19 (no full suite) · COST-6 (no audit) · COST-7 (no data pages) · COST-9 (no process outside cargo) · COST-11, COST-25 (no e2e) · COST-12, COST-13 (no scripts) · COST-14 (no CI) · COST-15 (no snapshot) · COST-17 (no images) · COST-20, COST-21 (not a verifier) · COST-22 (target in qa-artifacts) · COST-23 (short run) · COST-24 (one target dir) · COST-28 (no flake) · COST-32 (no qc env) · COST-37, COST-39 (leader / wrapper)

## Files
- crates/vr-ide/src/commands/explorer.rs
- crates/vr-ide/src/explorer_tree_tests.rs
- crates/vr-ide/src/remote_explorer_tests.rs

## Quick pass 1
Base ffd2f2cb. Finding (review_FU2.md, minor): a wait on a folder of an offline place that is not in `expanded` (section never read) is cleared by `!open`, and the file is not revealed after the reconnect.

- fixed: `auto_reveal` (crates/vr-ide/src/commands/explorer.rs) keeps the wait while the place is offline as long as the folder lies under one of the tree's roots that is not missing (`rooted`), open or not yet read. Whether the folder stays open is decided once the place is live: `sync_places` reads the roots and the open folders afresh; then a folder no longer in `expanded` clears the wait through the unchanged `!open` path. Live behaviour is unchanged (`open && waiting` as before).
- Clear paths: file change (else-branch) unchanged; place removed: `tree_of` None -> `rooted` false -> cleared; root removed or missing while offline: `rooted` false -> cleared; unreadable folder: after the reconnect, live path as before. Folder closed by hand while offline (the reviewer's care point): the wait is kept until the reconnect, then the folder is not in `expanded` -> cleared, nothing reopened. A root closed by hand while offline is reopened by `sync_places`' first read anyway (existing behaviour of the reconnect, not of the reveal), so the reveal carries on there.
- test: `crates/vr-ide/src/remote_explorer_tests.rs::remote_explorer_auto_reveal_on_a_section_never_read_waits_for_the_reconnect` — server file opened, place dropped, explorer shown for the first time (section never read, root not in `expanded`), three loop turns keep `reveal_wait == root`; reconnect -> root read -> the file is selected, focus stays in the editor, no notice.
- Red by reading on ffd2f2cb: turn 1 takes the else-branch, `!reveal_live` sets `reveal_wait = Some(root)`; turn 2: `open` false (set_roots never inserts roots into `expanded`; `add_server_place`/`sync_places` read nothing while the explorer is not loaded, and `show` happens after the drop) -> `reveal_wait = None` -> `assert_eq!(reveal_wait, Some(root))` fails. Green by reading: turns 2-3 return at `rooted && !reveal_live`; after the reconnect the root is expanded (`Tree::expand` inserts it, pending on `WouldBlock`), the wait holds while pending, then a quiet rerun opens `src` (waiting on it if late) and selects main.rs.
- Commands: `rustfmt --edition 2024` + `--check` on explorer.rs and remote_explorer_tests.rs -> `check=0`; no cargo command (the task's one check was used in round 0; compile read by hand: `ExplorerRoot::missing`, `Explorer::root_of`, `reveal_wait`, `expanded` are fields/methods already used in these files).
- Rule rows touched: BASE-3 (1 more test, red by reading), BASE-32 (clear paths kept), BASE-46 (compile not re-run: USER-20 one check per task, used), COST-31 (closed-by-hand-offline case listed above), COST-5 (nothing started).

### Files
- crates/vr-ide/src/commands/explorer.rs
- crates/vr-ide/src/remote_explorer_tests.rs
