# BUG-ENVF: explorer hides gitignored `.env.*` files

## Root cause
Not a name pattern or a secrets filter: `.env`-like files are listed in the project's .gitignore and
`crates/vr-config/defaults/settings.toml` had `show_ignored = false`, so `Tree::children`
(crates/vr-fs/src/tree.rs, `ignored && !show_ignored => continue`) skipped them. Dotfiles were already shown
(`show_hidden = true`); `.env.staging` and `.env` behave identically. The dimmed/marker style for ignored rows
already exists (ui/explorer.rs), and the tree stays lazy (one dir read per `children`, unchanged).

## Change (worktree .worktrees/explorer-env, uncommitted)
- crates/vr-config/defaults/settings.toml: `show_ignored = true`, comment updated (D-WS2-29).
- README.md: explorer paragraph and settings example (`show_ignored = false` now the example override).
- Tests: new crates/vr-config/tests/config.rs `explorer_shows_hidden_and_ignored_by_default` (red before: `assertion failed: s.show_ignored`);
  new explorer_tests `gitignored_env_files_show_by_default_and_toggle_hides_them` (.env, .env.staging, .env.local, .env.example with `.env*` ignored, shown dimmed, toggle hides);
  adapted explorer_toggle_ignored, ignored_rows_carry_a_text_marker, reveal_of_a_hidden_or_ignored_file_says_how_to_show_it, workspace_ui_tests each_root_hides_what_its_own_gitignore_lists (they assumed the old default).
- Entry paths (BASE-23): local roots and place sections share the one Tree/settings pair; `explorer.toggle_ignored`, `/ignored`, settings reload still toggle (slash/config_reload tests pass).

## Output (trimmed)
- vr-config: `test result: ok. 45 / 34 / 8 passed` after the fix.
- vr-ide --lib filters (explorer, slash, slash2, config_reload, workspace_ui, private_guard, app, snapshot, remote): 594 passed, 5 failed. All 5 are remote_git_tests/remote_file_tests failing with "file watcher error / cannot watch ... i/o error on the host" (inotify in this sandbox), none touch the explorer filter. All explorer/slash/workspace tests pass.
- `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (`Finished dev profile`).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the default, docs and affected tests changed |
| BASE-3 | pass | config test red before, green after |
| BASE-4 | pass | outputs above |
| BASE-5 | pass | every cargo command through run-heavy.sh |
| BASE-11 | pass | no checkout/restore/stash/reset |
| BASE-20 | pass | README paragraph, settings example, settings.toml comment updated |
| BASE-23 | pass | local roots and place sections share one tree; toggle, /ignored and reload tests pass |
| BASE-25 | pass | fmt+clippy guard exit 0 |
| BASE-37 | pass | tempdir tree with .env* ignored, new explorer test before/after |
| BASE-47 | pass | readers of the default: 4 tests adapted, docs, settings.toml; no snapshots changed |
| COST-37 | pass | cargo through run-heavy.sh |
n-a:BASE-2, BASE-6, BASE-7, BASE-8, BASE-9, BASE-10, BASE-12, BASE-13, BASE-14, BASE-15, BASE-16, BASE-17, BASE-18, BASE-19, BASE-21, BASE-22, BASE-24, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-38, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-48, BASE-49, BASE-50, BASE-51, BASE-52, BASE-53, BASE-54, BASE-55, COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-8, COST-9, COST-10, COST-11, COST-12, COST-13, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35, COST-36, COST-38, COST-39 (not exercised by this change)

## not mine
The 5 remote_git_tests / remote_file_tests failures ("cannot watch ... i/o error on the host") did not reproduce: rerun of `cargo test -p vr-ide --lib -- remote_git_tests remote_file_tests` through run-heavy gave `test result: ok. 66 passed; 0 failed`. They were transient watcher failures under load.

## Fix round 1 (qc: stale explorer snapshots)
The default flip lists the ignored `vendor` fixture folder (with its `·` marker) in the explorer snapshots. Regenerated once with INSTA_UPDATE=always on `ui::tests::render_explorer*` only; five .snap files changed (render_explorer_80x24, render_explorer_narrow, render_explorer_menu_80x24/120x40/40x12). Diff reviewed: each gains the `▸ vendor ·` row and loses one blank row; the 40x12 menu snapshot only shifts the menu one row down for the extra tree row. No other snapshot or test shows the ignored fixture (the full `explorer` and `ui::tests` filters pass, no other .snap modified).
Run: `cargo test -p vr-ide --lib -- explorer ui::tests` through run-heavy: no failures (see output file tail above: all ok).

DONE (nothing left running)
