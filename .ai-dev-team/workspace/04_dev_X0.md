# X0 Merge master into team/s2-26-int — HANDOVER (context limit)

Worktree `.worktrees/s2-26-int` (int 41e7ab9), `git merge --no-commit master` (95e8819) run; merge in progress, nothing staged by me (working-tree resolutions only; the leader stages: `git add -A` after review). No conflict markers left in any file (checked with grep). Scratch helpers: `/tmp/claude-1000/s/821533029965/scratchpad/res.sh` (per-hunk resolver: `. res.sh; res <file> o|t|ot|to|k ...`), `d3.sh <path>` (diff3 view of a conflict from the index stages :1/:2/:3 — stages still exist because nothing is staged).

Key fact found: master is a parallel implementation of almost all of UX3 (commits 2b6b1225/1c3bef54 one theme, b26e05d0 calendar + disk cleanup removed entirely incl. crate vr-almanac, 495d162b + 4 follow-ups explorer WORKSPACES section, a573ec9d/dd3a8af5 drag-select + URL underline, 241df8ab dotenv in go to file, 18478071/b2f280b7/e23d38ba new welcome).

## Resolution per conflicting file (which side won)
- README.md: master (short landing page; mentions no removed feature).
- vr-config/src/settings.rs: int (font_family tests) + master's show_hidden value_text assert kept.
- vr-config/tests/config.rs: int (scrollback as the bad-value key).
- vr-fs/src/file_index.rs: int U6 (all git-ignored files listed, HEAVY_DIRS pruned); master's dotenv-only second pass (`is_dotenv_name`, `dirs` re-read) deleted; master test ported as `file_index_lists_dotenv_files_even_when_gitignored` without its two negatives (.envrc / environment.ts are ignored files, which U6 lists by design). HEAVY_DIRS doc comment fixed (queued gate fix).
- app.rs: welcome-hit hunk master (no DiskCleanup, Recent = recent file); NO_FOLDER = master text "add a workspace folder first (+ in WORKSPACES)".
- commands/calendar.rs, commands/cleanup_tests.rs, ui/welcome_calendar.rs: deleted (master removed calendar + disk cleanup; master is later, 19:40 Dec 15 vs UX3 17:00). FLAG for leader: brief assumed calendar stays without commands; master removed it whole.
- commands/dialog.rs, commands/registry.rs, place_table.rs: master.
- commands/slash.rs: int (comment hunks only).
- config_reload.rs: int (U10 unknown key = warning).
- config_reload_tests.rs: master (show_hidden instead of theme).
- Workspace section: master implementation kept whole (`git show :3:` written): app_workspace.rs, commands/explorer.rs, commands/explorer_menu.rs, commands/explorer_ws.rs, completion_tests.rs, empty_workspace_tests.rs, folder_picker.rs, nested_add_tests.rs, place_audit_tests.rs, place_tests.rs, remote_connect_ws_tests.rs, ui/explorer.rs, ui/tests/palette_detail.rs, workspace_ui_tests.rs, slash_tests.rs, slash2_tests.rs, i18n en/vi (all 6 hunks), the 3 render_slash_error snapshots (master's kept; master's slash_tests still renders them). Reason: master's has missing-folder marks, off-UI-thread recheck, Open on a missing row, place-audit marks, and ported /ws tests; int's U4 had none of those.
- theme.rs, theme/ansi.rs, theme/explorer.rs, theme/palette.rs, theme/graphite.rs: int (graphite, D-UX3-10, explorer dirs bold U8). `sunday` field removed (calendar gone); `meter_track: Style` added (master's welcome monitor needs it) = fg(line surface); saturation test pushes meter_track instead of sunday.
- ui/welcome.rs + ui/tests/welcome_tests.rs: master whole (one-pane welcome, monitor rows, panel-terminal case, Add button only without a folder). FLAG: master's welcome lists no workspaces at all (they live in the explorer WORKSPACES section), so UX3 "one workspace per line / no + Add for an existing workspace" holds by absence; int's workspace_rows/listed_workspaces not ported.
- commands/terminal.rs: ONE drag implementation = master's frozen grid (held snapshot from press to release, end_drag on any missed release) + int U1 (click_pending: a click that stays on its cell goes to a mouse program, drag always selects D-UX3-7; copy to CLIPBOARD + PRIMARY; sel_text keeps a finished selection through output). Release now: click_program or copy_selection, then end_drag(). Int's `selecting = false` on a new press replaced by `end_drag()` (else the grid stayed frozen). `keeps_selection` lost its `selecting` arg (a held grid never reaches it).
- Links: ONE implementation = int U2 `links::highlight` (URLs, OSC 8 and openable paths, skips selection and cursor, theme.info + underline). Master's duplicate deleted: TermTab.urls field + urls(), set_grid's url scan, the URL block in ui/terminal_view.rs render_cells, vr-term `url_spans` + `cell_spans` + its test (crates/vr-term/src/hyperlink.rs and lib.rs restored to merge base df0135b; int never touched them). Master's "concealed cells stay blank" ported into highlight (hidden cells skipped) + new test `links_tests::a_concealed_link_is_not_underlined`. Master test `terminal_tests::urls_are_always_underlined_in_the_link_colour` kept (its `t.urls()` assert removed).
- terminal_tests.rs: int for the 3 theme hunks.
- explorer_tests.rs: int names/asserts for ignored rows (dimmed, no marker), 2588 hunk master form.
- git_tests.rs, ui/editor_view.rs, ui/folder_picker.rs: int. language_snapshot_tests.rs: master (int's line was broken).
- ui/tests/preview.rs: int (kept page()+write_theme_previews) — DOES NOT COMPILE: master removed grid_html/esc → take master's side of hunk 1 (delete int's page() and write_theme_previews), keep hunk 2 int.
- window_frontend.rs: master `palette()` (true-colour theme), `dark` field dropped (int removed WindowOptions.dark). window_frontend_tests.rs: master.
- docs/commands.md, keymap.md, languages.md: master (plain rewrite). docs/usage.md (auto-merged) edited: drag selects + release copies, drag selects in mouse programs too (plain click goes to the program), "Links are underlined", Go to File finds ignored files like `.env` but not node_modules/target. NOTE D-UX4-3 will change the mouse-program line later (UX4 scope).

## cargo check (check1.log in qa-artifacts/X0) — 1 lib error + test errors
1. lib: `crates/vr-ide/src/ui/explorer_menu.rs` E0283 "type annotations needed ... `raw`" — not yet inspected (line in check1.log). Likely Span::raw on a Cow label: int's Item.label became Cow (int's explorer_menu had `Cow::Borrowed(REMOVE_ROOT)`), master's is &'static str; ui/explorer_menu.rs auto-merged int's code. Fix to master's form.
2. preview.rs: see above.
3. `crates/vr-ide/src/explorer_ws_tests.rs` (int-only file, int API: WsRowKind, save_as, click, open_ws, label, WsEntry.open/path, RemoveFolder, Open(RecentWorkspace)) — ~25 errors. Plan: delete the file and its `mod` line in lib.rs; port the wanted behaviours onto master's API in workspace_ui_tests.rs:
   - `menu_action_follows_the_picked_workspace_after_a_reorder`: master's WsAction::Open(usize)/Forget(usize) index the view at run time → stale after a reorder between menu open and choice (U4 review minor). Port: WsAction::Open/Forget carry `RecentWorkspace` (drop `Copy` derive), `menu_items` builds them from `entry(app,i)`, `open`/`forget` find the view entry by `same()`; `activate` maps the row index at click time. Then port the test.
   - `picking_an_open_folder_selects_its_row_with_a_notice`: port U4 `add_refused` (ceda0def app_workspace.rs): Duplicate → explorer visible, ensure_loaded, reveal_path (both exist in master's commands/explorer.rs), Info notice `ws.already_here` = "workspace: {name} is already in the workspace" (vi: add); used in answer_folder_picker (line ~116) and drain (add `JobDone::Add(Err(e)) => { self.add_refused(e); self.dirty = true; return; }` before `JobDone::Add(r)`).
   - `a_file_command_on_a_section_row_says_it_is_no_file`, `no_section_without_a_recent_workspaces_store`: check master behaviour first; port only if master lacks it.
4. After lib compiles, more errors may surface (int auto-merged code using int-only names); run check again.

## Left to do
- Fix the above, `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/X0/target, CARGO_PROFILE_DEV_DEBUG=0), then related tests: `-p vr-ide terminal links welcome explorer workspace config_reload slash`, `-p vr-config`, `-p vr-fs`, `-p vr-term`.
- USER-22 grep (zero hits outside history): `theme_switch|synthwave|dracula|Theme::named|from_name|calendar|almanac|cleanup\.open|DISK_CLEANUP|workspace\.(open|add_folder|remove_folder|save_as|open_recent|add_workspace)|/ws |IGNORED_MARK|url_spans|sunday`.
- rustfmt only the files changed by hand (file_index.rs, theme.rs, palette.rs, graphite.rs, terminal.rs, terminal_view.rs, links.rs, links_tests.rs, terminal_tests.rs, window_frontend.rs, app.rs).
- Snapshots: not regenerated; expected to change: welcome/terminal/explorer/slash snapshots rendered under graphite instead of master's palette (every master snapshot with colours is text-only in insta? check `.snap` diffs at the gate), plus master snapshots that drew URL underline.
- Notes sections still to write: Tests kept/removed list, `## Self-review`, `## Rule compliance` table (rule-checks.sh notes-table).

## Tests removed / kept so far
- Removed: int welcome_tests calendar/workspace-row/sunday tests (welcome is master's), int cleanup_tests (feature gone), int slash /ws-removal tests superseded by master's slash_tests, vr-term url_spans test (duplicate implementation removed).
- Kept: master workspace_ui_tests section tests, U1 terminal drag tests (auto-merged), master drag-freeze tests, U2 links tests, master URL underline test, U6 file_index tests + ported dotenv test.

unverified: tree not compiled since the links/terminal/file_index edits after check1.

HANDOVER X0
- (cont) explorer_menu.rs ui = master; preview.rs hunk1 master; explorer_ws_tests.rs deleted + mod line (W1 moves WORKSPACES to welcome; no port).
