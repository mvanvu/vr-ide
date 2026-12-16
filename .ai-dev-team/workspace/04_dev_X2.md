# X2 Explorer tree: compact folders, auto reveal setting, Collapse All, indent guides

Worktree `/home/vu-dev/DEV/vr-ide/.worktrees/x2` (branch `team/x2` from `team/ux4` aef70637). Not committed.
REQ-UX4 3, 4, 5, 7. Packs REAL, EASE, GOLDEN.

## VS Code source (USER-26, D-UX4-26) — raw.githubusercontent.com/microsoft/vscode/main
Copies kept in `$TEAM_WS/qa-artifacts/X2/vscode/`.
- `src/vs/workbench/contrib/files/browser/files.contribution.ts`: `explorer.compactFolders` boolean, default `true` ("single child folders will be compressed in a combined tree element"); `explorer.autoReveal` `true | false | 'focusNoScroll'`, default `true` ("Files will be revealed and selected"); `explorer.autoRevealExclude` default `{ '**/node_modules': true, '**/bower_components': true }`.
- `src/vs/workbench/contrib/files/browser/views/explorerViewer.ts` `ExplorerCompressionDelegate.isIncompressible`: `stat.isRoot || !stat.isDirectory || … || (!stat.parent || stat.parent.isRoot)` — a root never merges with its child, a direct child of a root starts a chain but never joins the root, files never join. `CompressedNavigationController` starts on `items.length - 1`: commands act on the LAST folder of the chain.
- `src/vs/workbench/contrib/files/common/explorerModel.ts` `fetchChildren` → `fileService.resolve(..., { resolveSingleChildDescendants })`; `src/vs/platform/files/common/fileService.ts`: a folder that is the only entry of its parent is read too (`siblings === 1`), so opening `src` shows `src/main/java` at once.
- `src/vs/workbench/contrib/files/browser/views/explorerView.ts`: `selectActiveFile` runs on `onDidActiveEditorChange` and when the view becomes visible; `selectResource` expands the parents, scrolls only when the row is off screen, sets tree focus + selection (never DOM focus: the editor keeps the keys). `collapseAll()`: multi-root — when any root has an expanded child, collapse the roots' children and keep the roots open; else `tree.collapseAll()`. Action `workbench.files.action.collapseExplorerFolders` "Collapse Folders in Explorer" has no key.
- `src/vs/workbench/browser/actions/listCommands.ts`: `list.collapseAll` — `KeyMod.CtrlCmd | KeyCode.LeftArrow` while a list/tree has focus.
- `src/vs/base/browser/ui/tree/abstractTree.ts` `_onDidChangeActiveNodes`: the active guide is the focused node's own when it is an expanded folder with children, else its parent's. `src/vs/platform/theme/common/colors/listColors.ts`: `tree.indentGuidesStroke` dark `#585858`, `tree.inactiveIndentGuidesStroke` = 40 % of it (the active guide is the brighter one). `src/vs/platform/list/browser/listService.ts`: `workbench.tree.renderIndentGuides` default `onHover`; REQ 7 (user-approved) asks for always-drawn guides.

## Progress
- survey + VS Code sources read; notes started
- code (first pass): `Row.compact` + `Row::{shown_name, first_path, stands_for}`, `Explorer::{compact, revealed, read_chain, compact_chain, collapse_all_folders, has_open_below_roots}`; `explorer.collapse_all`; `auto_reveal` (from `App::tick`) + `reveal_quiet`; `set_compact`; settings; ui guides; keymap; docs.
- this round: test module registered (`lib.rs`), guessed helper names fixed (`explorer_tests::two_places` made `pub(crate)` with its fields `app, ssh, local, server`; `DialogAction::NewEntry { dir, .. }`; prompt text via `DialogWidget::Prompt(p).input.text()`; title via `App::cmd_title`), workspace check clean, 16/16 new tests green, 5 red proofs, related runs green, 124 snapshots accepted (guides only), rustfmt, notes.
- `ExplorerRoot` lost its doc comment in the first pass (MAX_CHAIN was inserted between them): restored.

## Decisions
- D? (X2) Collapse All key: VS Code's own `list.collapseAll` key `ctrl+left` (listCommands.ts), bound in `[explorer]` only. Key check (USER-5): `grep -n ctrl+left crates/vr-config/defaults/keymap.toml` → only line 132 `[explorer] "ctrl+left" = "explorer.collapse_all"`; no global binding; `handle_builtin_key` returns early on CONTROL so the explorer's own Left is untouched; the editor's built-in ctrl+left word move is a different context; vr-ide reserves no desktop key list in code (`vr-config/src/keymap.rs` `RESERVED_COMMANDS` = `focus.editor` only) and the GNOME defaults take `super+left` / `ctrl+alt+left`, not `ctrl+left`. Legacy terminals send it as `ESC [1;5D` (added to `app_tests::legacy_event`; `every_keyset_v2_key_runs_its_command` passes). Title copies VS Code: "Explorer: Collapse Folders in Explorer".
- D? (X2) Collapse All follows VS Code's multi-root rule in every tree (workspace roots and connected SSH connection trees): first press folds everything below the roots, the next folds the roots; section headers / add rows are never touched. A compact row folds at its last folder, so the chain stays one row (VS Code keeps resolved chains compressed). Cursor goes to the nearest row still showing its path.
- D? (X2) compact chains follow VS Code `isIncompressible`: a root never merges, a root's direct child may head a chain, files never join; commands on a compact row act on its LAST folder (VS Code `CompressedNavigationController` starts on the last item). Opening a non-root folder reads ahead its single-child folder chain (VS Code `resolveSingleChildDescendants`), at most `MAX_CHAIN` = 64 levels; a root's only child is not read ahead. Click on a compact row acts on the whole row (no per-segment click).
- D? (X2) git roll-up of a compact row is taken from its FIRST folder (filtered hidden/ignored entries inside the chain still show the dot).
- D? (X2) auto reveal = VS Code `explorer.autoReveal: true` (no `focusNoScroll` value; setting is a bool `explorer_auto_reveal`) + `autoRevealExclude` default (node_modules, bower_components) + never opens a gitignored folder; silent (no notices); never changes `app.focus`; runs from `App::tick`, only when the active file changes or the panel is shown again (`Explorer.revealed`), so a folder closed by hand stays closed.
- D? (X2) indent guides always drawn (REQ 7; VS Code default is onHover), `│` at the chevron column of each ancestor level (INDENT 2 → cols 0,2,4…), theme tokens reused: `indent_guide` (dim) / `indent_guide_active`; active folder = VS Code `_onDidChangeActiveNodes`; drawn on tree rows only (files, folders, reading row, connected connection rows, folder-error rows), never on section headers/add rows/status lines; clipped at the panel width.
- D? (X2) settings names: `explorer_compact_folders`, `explorer_auto_reveal` (flat keys like `show_hidden`), both default true like VS Code; `/set` and live reload apply them (`slash::apply_settings` → `explorer::set_compact`, `revealed = None`).
- Decisions followed: D-UX4-23 (WORKSPACES built like SSH: the same row model, compact and guides apply to both sections, `a_connection_tree_compacts_like_a_workspace_tree`), D-UX3-8 (folders bold only: no colour added to compact rows; guides use the existing guide tokens), D-UX4-26 (VS Code values cited above).

## Older tests changed (why, per test)
- `explorer_git_tests::narrow_explorer_drops_the_badge_before_cutting_the_name`: the indent of a depth-1 file now holds the root's guide `│` (REQ 7); the name check strips `│` and blanks instead of blanks only. The badge/name assertions are unchanged.
- `explorer_tests::ssh_snapshots::s1_f_folder_error`: same — the error row's indent holds guides (REQ 7: error rows sit in the tree); the `!` text and the 80-col short text are still asserted exactly.
- `tests/remote_guard.rs` helper `expand` (used by `remote_guard_home_overlap_explorer_commands`): it pressed Enter when the WINDOW tree's `expanded` set lacked the folder; the folder sits in an SSH section tree, so the check was always "closed". With compact folders (REQ 3) opening `.config` already opens its only folder `vr-ide`, and the extra Enter closed it. The helper now asks the row's own tree (`Explorer::is_expanded(row)`). The guard's assertions (where the write lands, the local decoy untouched) are unchanged.
- `app_tests::KEYSET_V2` row `("explorer", "ctrl+left", "explorer.collapse_all")` + `legacy_event` bytes `ctrl+left` → `ESC [1;5D`.
- `crates/vr-config/tests/config.rs` `KEYSET_V2` + `KNOWN`: added `explorer.collapse_all` (`[explorer] ctrl+left`) and `changes.review` (`global ctrl+shift+g`, already in the default keymap but missing from both lists, which failed `defaults_load_without_user_file`, `unknown_command_reported`, `documented_keymap_examples_are_valid`).
- `explorer_tests::two_places` / `TwoPlaces` + fields made `pub(crate)` for the connection-tree test.

## Files
crates/vr-ide/src/commands/explorer.rs
crates/vr-ide/src/ui/explorer.rs
crates/vr-ide/src/app.rs
crates/vr-ide/src/commands/slash.rs
crates/vr-ide/src/place_table.rs
crates/vr-ide/src/i18n/en.toml
crates/vr-ide/src/i18n/vi.toml
crates/vr-ide/src/lib.rs
crates/vr-ide/src/explorer_tree_tests.rs (new)
crates/vr-ide/src/explorer_tests.rs
crates/vr-ide/src/explorer_git_tests.rs
crates/vr-ide/src/app_tests.rs
crates/vr-ide/tests/remote_guard.rs
crates/vr-config/src/settings.rs
crates/vr-config/tests/config.rs
crates/vr-config/defaults/settings.toml
crates/vr-config/defaults/keymap.toml
docs/keymap.md
docs/configuration.md
docs/usage.md
README.md
124 snapshot files under crates/vr-ide/src/snapshots/ and crates/vr-ide/src/ui/snapshots/ (listed by name under `## Snapshots changed`)
Team files (main tree): $TEAM_WS/04_dev_X2.md, $TEAM_STATE/capabilities.md (one line).

## Tests added (crates/vr-ide/src/explorer_tree_tests.rs, 16)
opening_a_folder_shows_its_single_child_chain_as_one_row · a_root_never_merges_with_its_only_folder_and_files_never_join_a_chain · closing_a_compact_row_keeps_the_chain_and_reopens_it · rename_new_file_and_delete_on_a_compact_row_act_on_its_last_folder · cursor_and_selection_stay_on_their_folder_when_a_chain_grows_or_splits · compact_folders_off_shows_every_folder_of_the_chain · a_compact_row_shows_the_git_dot_of_changes_anywhere_in_its_chain · a_connection_tree_compacts_like_a_workspace_tree · collapse_all_folds_below_the_roots_then_the_roots_and_never_section_rows · collapse_all_has_one_key_in_the_explorer_and_a_palette_title · opening_a_file_reveals_and_selects_it_and_the_editor_keeps_the_keys · a_folder_closed_by_hand_stays_closed_while_the_same_file_is_active · auto_reveal_leaves_ignored_and_node_modules_folders_closed · auto_reveal_off_or_a_hidden_explorer_leaves_the_tree_alone_until_shown · indent_guides_mark_each_level_and_the_active_folder_is_brighter · indent_guides_fit_a_narrow_explorer_and_skip_section_rows.
Plus `vr-config` `settings::tests::explorer_compact_folders_and_auto_reveal_default_on_like_vs_code`.

## Red proof (BASE-51: files copied to $TEAM_WS/qa-artifacts/X2/red_*.rs, restored with cp, `cmp` → RESTORED)
- (a) `compact_chain` never compacts (`if true {`): 12 FAILED (all compact, collapse, reveal-chain, guides and git-dot tests), 4 passed.
- (b) `auto_reveal` returns at once: 3 FAILED (`opening_a_file_reveals…`, `a_folder_closed_by_hand…`, `auto_reveal_off_or_a_hidden…`).
- (c) guides always the dim token: 1 FAILED (`indent_guides_mark_each_level_and_the_active_folder_is_brighter`).
- (d) `collapse_all_folders(true)` always: 1 FAILED (`collapse_all_folds_below_the_roots_then_the_roots…`).
- (e) reveal opens ignored / excluded folders (`if false && …`): 1 FAILED (`auto_reveal_leaves_ignored_and_node_modules_folders_closed`).

## Commands run (run-heavy, CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/X2/target, CARGO_PROFILE_DEV_DEBUG=0)
- `cargo check --workspace --all-targets`: first run 1 error (borrow in a new test, fixed); final run exit 0, no warnings.
- `cargo test -p vr-ide explorer_tree_tests`: 16 passed.
- `cargo test -p vr-ide -- explorer workspaces_section snapshot app_tests` (lib + test targets): lib `test result: ok. 315 passed; 0 failed`; other targets ok (43, 28, 8 passed); `--test remote_guard`: see below.
- `cargo test -p vr-config`: all targets ok (config.rs 28 passed after the table fix).
- `cargo test -p vr-ide --test remote_guard -- explorer …`: see `## Guard run`.
- Snapshots: one run with `INSTA_UPDATE=new INSTA_FORCE_PASS=1`, each `.snap.new` checked by a script (every changed cell is blank → `│`, same line count, header unchanged) → 124 guides-only, 0 other; moved to `.snap`; `find -name '*.snap.new'` → 0.
- `rustfmt --edition 2024` on the changed .rs files only.
- Nothing running now.

## Failure cases
- compact row hides a git roll-up / badge: test explorer_tree_tests.rs::a_compact_row_shows_the_git_dot_of_changes_anywhere_in_its_chain
- rename / new file / delete on a compact row act on the wrong folder: test explorer_tree_tests.rs::rename_new_file_and_delete_on_a_compact_row_act_on_its_last_folder
- cursor / selection across a compaction change: test explorer_tree_tests.rs::cursor_and_selection_stay_on_their_folder_when_a_chain_grows_or_splits
- root merging / files in a chain: test explorer_tree_tests.rs::a_root_never_merges_with_its_only_folder_and_files_never_join_a_chain
- SSH connection trees compact too: test explorer_tree_tests.rs::a_connection_tree_compacts_like_a_workspace_tree
- Collapse All never folds section headers/add rows, two-stage, cursor kept: test explorer_tree_tests.rs::collapse_all_folds_below_the_roots_then_the_roots_and_never_section_rows; one key: test explorer_tree_tests.rs::collapse_all_has_one_key_in_the_explorer_and_a_palette_title
- reveal expanding ignored / node_modules folders: test explorer_tree_tests.rs::auto_reveal_leaves_ignored_and_node_modules_folders_closed; huge folders: n-a beyond that — vr-ide lists folders whole (no child limit like VS Code's MAX_CHILDREN); reveal opens only the folders on the file's path
- reveal stealing focus: test explorer_tree_tests.rs::opening_a_file_reveals_and_selects_it_and_the_editor_keeps_the_keys
- reveal reopening a folder the user closed: test explorer_tree_tests.rs::a_folder_closed_by_hand_stays_closed_while_the_same_file_is_active
- setting off / hidden explorer: test explorer_tree_tests.rs::auto_reveal_off_or_a_hidden_explorer_leaves_the_tree_alone_until_shown
- guides off by one at depth 0 / last child / active folder: test explorer_tree_tests.rs::indent_guides_mark_each_level_and_the_active_folder_is_brighter; 19-col explorer + section rows: test explorer_tree_tests.rs::indent_guides_fit_a_narrow_explorer_and_skip_section_rows
- snapshot churn: 124 snapshots checked cell by cell (guides only), listed below
- n-a: background/foreground, sign-out, network loss, double submit, server ownership, file writes (no write path added; commands reuse the existing rename/new/delete paths, guard test `remote_guard_home_overlap_explorer_commands` covers them on a compact row in an SSH section)

## Self-review
- Commands on a compact row: `Row.path` is the chain's last folder, so rename / new / delete / targets / copy act there (test). `Left` goes to the parent of the chain's FIRST folder (`first_path`), so it never lands inside the chain.
- `rebuild` keeps the cursor and selection on the folder when a chain grows or splits (`stands_for`); `select_path` finds a folder inside a chain.
- Auto reveal: once per active-file change (`revealed`), reset when the panel is hidden or the setting changes; never sets focus; returns silently on a folder that cannot be read; ignored / node_modules / bower_components folders on the path stop it (the explicit `explorer.reveal` command still opens them, as before).
- Remote section trees: symlinked folders on a server are never read ahead or compacted (same rule as listing them); a late (`WouldBlock`) answer in a chain shows the reading row.
- Guides: computed per row from depth only, clipped at the inner width; the name starts after the indent, so a guide never covers text (test). Section header/add/status rows carry none.
- Known limit: a chain read ahead by `read_chain` only happens on a synchronous answer; when a remote listing of the first folder is late, the chain is shown as separate rows until the user opens the next one (it then compacts). Matches the tree state; no wrong path is ever shown.
- Leftover divider loop in ui/explorer.rs left as is (SP1). X3 work not touched.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: explorer command/ui, settings, keymap, docs, tests only; no welcome, vr-term, terminal, vr-window app.rs, ui/layout.rs, ui/mod.rs edits |
| BASE-2 | pass | existing rename/new/delete/reveal paths reused; `Row` gains one field, all constructors set it |
| BASE-3 | pass | ## Red proof: 5 mutations, each failing the tests it targets |
| BASE-4 | pass | ## Commands run: check exit 0; explorer_tree_tests 16 passed; lib related 315 passed; vr-config ok |
| BASE-5 | pass | cargo only through run-heavy.sh; nothing left running |
| BASE-6 | pass | comments in English, describe behaviour (`read_chain`, `compact_chain`, `auto_reveal`, `guides`); no history narration |
| BASE-7 | pass | no commit; ## Files lists every file |
| BASE-9 | pass | compact names go through `display_name` → `safe_text::sanitize` like single names; reveal and Collapse All stay inside the row's place tree |
| BASE-14 | pass | check / tests as background tasks, output read once on notification |
| BASE-15 | pass | no process stopped |
| BASE-16 | pass | ## Reuse table |
| BASE-19 | pass | notes kept from the start, ## Progress lines |
| BASE-23 | pass | local window tree and SSH section trees: `a_connection_tree_compacts_like_a_workspace_tree`, `collapse_all_folds_below_the_roots…` (sections), guard `remote_guard_home_overlap_explorer_commands` |
| BASE-24 | pass | no git add/rm/stash/checkout |
| BASE-25 | pass | `rustfmt --edition 2024` on changed files; guard `remote_guard` explorer tests run (## Guard run); clippy at the batch gate |
| BASE-32 | pass | D-UX4-23, D-UX3-8, D-UX4-26 followed (## Decisions); D? (X2) lines recorded |
| BASE-38 | pass | rustfmt only on the 13 changed .rs files |
| BASE-51 | pass | mutation / debug copies in qa-artifacts/X2 (`red_*.rs`, `remote_guard.rs.orig`), restored, `cmp` → RESTORED |
| BASE-54 | pass | CARGO_TARGET_DIR and logs in $TEAM_WS/qa-artifacts/X2 |
| BASE-56 | pass | only REQ 3/4/5/7 behaviour; two settings because VS Code exposes the same two (`explorer.compactFolders`, `explorer.autoReveal`) |
| COST-1 | pass | heavy commands through run-heavy.sh |
| COST-3 | pass | no polling; background tasks with notification |
| COST-5 | pass | nothing left running |
| COST-8 | pass | multi-file reads per command; perl -pi / Edit for edits |
| COST-10 | pass | related set by filters (explorer, workspaces_section, snapshot, app_tests, vr-config) |
| COST-15 | pass | snapshots regenerated once after the code was final; 124 accepted, all guides-only (## Snapshots changed) |
| COST-16 | pass | trimmed output in ## Commands run |
| COST-26 | pass | related tests only; one older failure set fixed in the config test tables (## Older tests changed) |
| COST-31 | pass | ## Failure cases, ## Self-review |
| COST-37 | pass | one target dir reused for check, tests, red proofs |
| COST-38 | pass | one workspace check + related tests; full suite at the batch gate |
| REAL-4 | pass | guides use the theme's `indent_guide` / `indent_guide_active` tokens (no new colour); test asserts both colours |
| REAL-11 | pass | guides clipped at the panel width; 19-col explorer keeps names: `indent_guides_fit_a_narrow_explorer_and_skip_section_rows` |
| REAL-13 | pass | guide at the chevron column of each level, aligned with the folder above (VS Code indent rule): `indent_guides_mark_each_level…` |
| EASE-1 | pass | one key for Collapse All in the explorer (`collapse_all_has_one_key…`); compact rows save rows; reveal needs no key |
| EASE-2 | pass | reveal never takes the keys from the editor (`opening_a_file_reveals_and_selects_it_and_the_editor_keeps_the_keys`) and respects a folder closed by hand (`a_folder_closed_by_hand…`) |
| GOLDEN-1 | pass | 124 snapshots changed, each diff checked cell by cell: blank → `│` only (## Snapshots changed) |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | pass | `ctrl+left` only in `[explorer]` (keymap.toml:132), no other binding of the key, not a desktop key (## Decisions); table row in docs/keymap.md; `KEYSET_V2` tables updated |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | chain building, reveal timing, Collapse All stages and guide tone decided in code (`compact_chain`, `auto_reveal`, `collapse_all`, `active_guide`) |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | fixtures use `shop`, `one`, `repo`, `bob@devbox`, `web`; docs name VS Code only |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | pass | README one line; docs/configuration.md two lines; docs/keymap.md and docs/usage.md one row each; no IDs |
| USER-26 "when the user asks for something like VS Code, read VS Code's real values and behaviour from its official source and copy them; never invent; cite the source." | pass | ## VS Code source (file paths in microsoft/vscode, copies in qa-artifacts/X2/vscode/) |

n-a: BASE-8 (no dependency change) · BASE-11, BASE-12, BASE-13 (own worktree; nothing outside the repo; no untracked file deleted) · BASE-17 (no install) · BASE-18 (no sub-agents) · BASE-20, USER-22 (nothing removed) · BASE-21 (no secrets in output) · BASE-22 (setting names follow the flat `show_hidden` style; no env var or table) · BASE-26 (no rewrite) · BASE-27, BASE-29, BASE-30, BASE-31, BASE-40, BASE-41, BASE-43 (no shared data, browser, containers, outward writes or access rules) · BASE-28 (no third-party code; VS Code values cited, not copied code) · BASE-33 (no other system state) · BASE-34 (no blocked step) · BASE-35, BASE-52 (leader rules) · BASE-36 (in app scope) · BASE-37 (not a runtime defect fix) · BASE-39 (no schema) · BASE-42 (no test settings change) · BASE-44 (no fake adapter) · BASE-45 (no AC-n named) · BASE-46, BASE-48 (no runtime evidence on a real machine claimed) · BASE-47 (no fixed value reworked) · BASE-49 (no installed program probed) · BASE-50 (developer, not verifier) · BASE-53 (no outside stored value) · BASE-55 (terminal app; behaviour proven by app-level tests, no e2e suite in the profile) · COST-2, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader/qc duties) · COST-4, COST-19, COST-20, COST-21, COST-28 (no full suite or failure classification) · COST-6 (no audit) · COST-7 (no data/page check) · COST-9, COST-39 (no server or watcher started) · COST-11 (no e2e) · COST-12 (no outward requests in this round; VS Code sources read in the first pass) · COST-13 (no project scripts) · COST-14 (no CI) · COST-17 (no generated images) · COST-18 (no full run) · COST-22 (build dir is the task's qa-artifacts folder, cleared by the leader) · COST-23 (no long verification run) · COST-24 (warm target reused) · COST-25 (no load generator) · COST-27 (leader merges) · REAL-1, REAL-2, REAL-3, REAL-5, REAL-6, REAL-7, REAL-8, REAL-9, REAL-10, REAL-12 (no new screen, copy, icon set, motion, scrollbar or design source; USER-3 no UI spec) · EASE-3, EASE-4, EASE-5 (no new screen, form or input)

design_taste "minimal, nvim-like density; no decoration that costs space; calm graphite chrome, accents only where they carry meaning." — pass: guides sit in the existing blank indent (no column added), dim tone; only the active folder's guide is brighter; compact rows save rows.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| reveal a path in a place tree | capabilities.md, `grep -n "fn reveal" commands/explorer.rs` | reused `root_for`, `tree_of(_mut)`, `Explorer::expand`, `select_path` in `reveal_quiet` |
| guide colours | `theme/palette.rs` | reused `indent_guide`, `indent_guide_active` (editor guides) |
| git roll-up of a folder | X1 `git::row_git_at` | reused with the chain's first folder |
| two-place SSH fixture | `explorer_tests::two_places` | made `pub(crate)` and reused |
| apply a settings change | `slash::apply_settings` | extended for the two settings |

## Guard run
- `cargo test -p vr-ide --test remote_guard -- explorer workspaces_section snapshot app_tests`: before the helper fix `remote_guard_home_overlap_explorer_commands` FAILED ("home/.config/vr-ide expanded"; debug print showed the compact row `.config/vr-ide` closed by the extra Enter); after: `test result: ok. 3 passed; 0 failed` (home_overlap, mixed_window_explorer_actions, explorer_actions_reach_the_server_only).

## Snapshots changed (124, all guides-only: blank cell -> │ in the explorer column)
- vr_ide__explorer_tests__ssh_sections_120x40.snap
- vr_ide__explorer_tests__ssh_sections_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1ab_mixed_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1ab_mixed_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1ab_mixed_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1ab_mixed_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1_busy_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1_busy_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1_busy_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1_busy_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1c_empty_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1c_empty_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1c_empty_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1c_empty_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_offline_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_offline_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_offline_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_offline_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_reconnecting_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_reconnecting_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_reconnecting_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_reconnecting_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1f_folder_error_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1f_folder_error_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1f_folder_error_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1f_folder_error_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1g_restored_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1g_restored_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1g_restored_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1g_restored_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_auth_failed_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_auth_failed_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_auth_failed_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_auth_failed_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_connected_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_connected_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_connected_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_connected_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_host_key_changed_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_host_key_changed_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_host_key_changed_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_host_key_changed_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_offline_kept_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_offline_kept_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_offline_kept_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1h_menu_offline_kept_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_changed_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_changed_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_changed_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_changed_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_mismatch_password_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_mismatch_password_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_mismatch_password_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_mismatch_password_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_needs_input_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_needs_input_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_needs_input_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_needs_input_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_not_supported_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_not_supported_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_not_supported_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_not_supported_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_link_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_link_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_link_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_link_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_too_large_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_too_large_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_too_large_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s1k_too_large_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_collapsed_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_collapsed_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_collapsed_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_collapsed_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_connection_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_connection_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_connection_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_connection_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_header_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_header_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_header_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_cursor_on_header_vi_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_enter_menu_en_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_enter_menu_en_80x24.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_enter_menu_vi_160x48.snap
- vr_ide__explorer_tests__ssh_snapshots__ssh_s2_enter_menu_vi_80x24.snap
- vr_ide__remote_explorer_tests__remote_explorer_names_30x5.snap
- vr_ide__remote_explorer_tests__remote_explorer_reading_30x6.snap
- vr_ide__terminal_full_tests__ssh_first_line_strip_en_160x48.snap
- vr_ide__terminal_full_tests__ssh_first_line_strip_en_80x24.snap
- vr_ide__terminal_full_tests__ssh_first_line_strip_vi_160x48.snap
- vr_ide__terminal_full_tests__ssh_first_line_strip_vi_80x24.snap
- vr_ide__terminal_full_tests__ssh_long_name_strip_en_160x48.snap
- vr_ide__terminal_full_tests__ssh_long_name_strip_en_80x24.snap
- vr_ide__terminal_full_tests__ssh_long_name_strip_vi_160x48.snap
- vr_ide__terminal_full_tests__ssh_long_name_strip_vi_80x24.snap
- vr_ide__terminal_full_tests__ssh_lost_strip_en_160x48.snap
- vr_ide__terminal_full_tests__ssh_lost_strip_en_80x24.snap
- vr_ide__terminal_full_tests__ssh_lost_strip_vi_160x48.snap
- vr_ide__terminal_full_tests__ssh_lost_strip_vi_80x24.snap
- vr_ide__terminal_full_tests__ssh_starting_strip_en_160x48.snap
- vr_ide__terminal_full_tests__ssh_starting_strip_en_80x24.snap
- vr_ide__terminal_full_tests__ssh_starting_strip_vi_160x48.snap
- vr_ide__terminal_full_tests__ssh_starting_strip_vi_80x24.snap
- vr_ide__terminal_full_tests__ssh_strip_en_160x48.snap
- vr_ide__terminal_full_tests__ssh_strip_en_80x24.snap
- vr_ide__terminal_full_tests__ssh_strip_vi_160x48.snap
- vr_ide__terminal_full_tests__ssh_strip_vi_80x24.snap
- vr_ide__workspaces_section_tests__workspaces_one_en_120x40.snap
- vr_ide__workspaces_section_tests__workspaces_one_en_80x24.snap
- vr_ide__workspaces_section_tests__workspaces_one_vi_120x40.snap
- vr_ide__workspaces_section_tests__workspaces_one_vi_80x24.snap
- vr_ide__workspace_ui_tests__render_multi_root_explorer_120x40.snap
- vr_ide__workspace_ui_tests__render_multi_root_explorer_40x12.snap
- vr_ide__workspace_ui_tests__render_multi_root_explorer_80x24.snap
- vr_ide__ui__tests__render_explorer_80x24.snap
- vr_ide__ui__tests__render_explorer_menu_120x40.snap
- vr_ide__ui__tests__render_explorer_menu_40x12.snap
- vr_ide__ui__tests__render_explorer_menu_80x24.snap
- vr_ide__ui__tests__render_explorer_narrow.snap

## Fix round 1
Continued from the uncommitted edits a stopped developer left in the worktree; read and judged them, kept them as they were (they match the reviewer's suggested fix), proved them red→green.

### Findings → change
- [major] auto reveal gives up on a late remote listing → `crates/vr-ide/src/commands/explorer.rs`: `reveal_quiet` now returns `Option<PathBuf>`, the folder whose listing is still on its way (`is_pending`, which also covers a stale cache listing whose fresher answer is to come) when the next step is not listed yet; `None` when done or stopped for good (unreadable, unlisted, ignored, `node_modules`/`bower_components`). New field `Explorer::reveal_wait` holds that folder. `auto_reveal`, for the same active file: no wait → nothing; folder still open and pending → nothing (no reads, no selection); answer in and folder open → `reveal_quiet` runs again from the top and finishes (tree opened to the file, file selected, keys stay in the editor); folder closed by hand meanwhile → wait dropped, folder stays closed. A new active file resets the wait.
- [minor] local symlink loop in a compact chain → `read_chain` and `compact_chain` only chain `NodeKind::Dir`; a linked folder (local or remote) is a row of its own, read when opened. Loops can no longer repeat in a row name.
- [note] remote chain latency (N synchronous reads) — not in scope, report item.

### Judgement of the left-over edits
- Correct: state is set only on done/stopped-for-good; wait checks `expanded` so a manual close is honoured (EASE-2); nothing is read while waiting.
- Considered adding the `owed` set to the wait test: not needed, `list()` already marks a stale listing as pending (`stale && !fin`).
- Symlink rule: links never join a chain, the same rule remote already had — simpler than loop detection and VS Code shows a link as its own row anyway (D? (X2): links are not compacted, local or remote).

### Tests (red on a317693d, green after)
| Test | File | On a317693d | Now |
|---|---|---|---|
| `a_symlinked_folder_never_joins_a_chain` | crates/vr-ide/src/explorer_tree_tests.rs | FAILED (line 174, row names: chain followed the links) | ok |
| `remote_explorer_auto_reveal_selects_the_file_once_a_late_listing_arrives` | crates/vr-ide/src/remote_explorer_tests.rs | FAILED (line 1391, file never selected) | ok |
| `remote_explorer_auto_reveal_leaves_a_folder_closed_by_hand_while_its_listing_was_late` | crates/vr-ide/src/remote_explorer_tests.rs | ok (guard: keeps EASE-2 behaviour under the new wait) | ok |

Red proof (BASE-51): fixed `explorer.rs` copied to `$TEAM_WS/qa-artifacts/X2/fix1/explorer.rs.fixed`, base version written from `git show a317693d:…`, tests run (`fix1/red.log`: 1 passed, 2 failed), copy put back, `cmp` → RESTORED.

### Commands run (run-heavy, CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/X2/target)
- `rustfmt --edition 2024 --check` on the 3 changed files → exit 0, no diff.
- `cargo check --workspace --all-targets` → exit 0, 0 warnings.
- `cargo test -p vr-ide explorer` → lib `ok. 225 passed; 0 failed`; integration `ok. 3 passed; 0 failed`.
- `cargo test -p vr-ide --test remote_guard` → `ok. 36 passed; 0 failed; 1 ignored`.
- Snapshots changed: none.

### Self-review
- `reveal_quiet` callers: only `auto_reveal`; manual reveal (`reveal_at`) untouched.
- `reveal_wait` cleared on every new active file and when the wait ends; a failed late listing (not pending, no children) stops for good.
- No new notice, key, setting or i18n string; docs unchanged (behaviour the docs line already describes).

### Files (fix round 1)
crates/vr-ide/src/commands/explorer.rs
crates/vr-ide/src/explorer_tree_tests.rs
crates/vr-ide/src/remote_explorer_tests.rs

### Rule compliance (fix round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | 2 new tests FAILED on a317693d, green now; guard test green on both |
| BASE-4 | pass | check exit 0; explorer 225 + 3 passed; remote_guard 36 passed |
| BASE-6 | pass | doc comments on `reveal_wait`, `auto_reveal`, `reveal_quiet`, `read_chain`, `compact_chain` describe behaviour only |
| BASE-14 | pass | cargo runs as background tasks, output read once |
| BASE-24 | pass | no git add/rm/stash/checkout |
| BASE-38 | pass | rustfmt only on the 3 changed files |
| BASE-51 | pass | copy in qa-artifacts/X2/fix1, restored, `cmp` → RESTORED |
| BASE-54 | pass | target and logs in $TEAM_WS/qa-artifacts/X2 |
| COST-5 | pass | nothing left running |
| COST-10 | pass | related filters only (explorer, remote_guard) |
| EASE-2 | pass | `remote_explorer_auto_reveal_leaves_a_folder_closed_by_hand…`; focus stays in the editor (assert in the late-listing test) |
| GOLDEN-1 | pass | no snapshot changed |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | wait/retry decided in `auto_reveal` from tree state |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | fixtures `one`, `a`, `b`, `src/main.rs` |
| USER-26 "when the user asks for something like VS Code, read VS Code's real values and behaviour from its official source and copy them; never invent a look and call it VS Code." | pass | late reveal completes as VS Code's explorer `select(resource, reveal)` awaits resolution; sources from the first pass (## VS Code source) |

n-a: BASE-1, BASE-2, BASE-56 (scope unchanged from the first pass) · REAL-* (no visual change) · USER-5 (no key) · USER-22 (nothing removed) · USER-25 (no docs change) · COST-15 (no snapshot) · other rows as in the first-pass n-a line.

design_taste "minimal, nvim-like density; no decoration that costs space; calm graphite chrome, accents only where they carry meaning." — pass: no visual change.

DONE X2

## Paused
- 15:58 (merge ux4, sonnet): merge team/ux4 into team/x2: code auto, 120 snapshot conflicts (list qa-artifacts/X2/conflicts.txt) now hold ux4's version, no markers; check ok; INSTA_UPDATE=always regeneration cut mid-way in the explorer filter. Next: rerun the six filters (explorer, workspace, terminal_full, remote_explorer, --test remote_guard, ui::tests) with INSTA_UPDATE=always, script-diff each against ux4 = guide glyphs only, write ## Merge ux4, DONE. (Pause commit concluded the merge as-is.)
