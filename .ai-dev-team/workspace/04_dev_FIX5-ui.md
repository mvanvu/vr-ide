# FIX5-UI: right panel row (AC-7), welcome visibility (AC-6), hand pointer (AC-4)

## State: finished (second agent)
Worktree /home/rainy/DEV/vr-ide/.worktrees/fix5-ui (base edc4a0e0). `dist` untracked was there before.

## Done
- AC-7: ui/layout.rs place_terminal_right starts at tabs.y (ed.y when there is no tab row) and ends at the editor's bottom; spawn_size uses the same function.
- AC-6: ui/welcome.rs `visible` (no tabs, no left column drawn, panels = welcome + terminal + find box <= 2); NO_FOLDER (app.rs), en/vi no_folder, docs/usage.md updated.
- AC-4: Pointer::Hand in frontend.rs (OSC 22 "pointer"), window_frontend.rs, vr-window/src/app.rs; click_targets.rs (App::click_target, order of route_mouse); hit helpers shared with the click handlers; divider.rs PointerAt + App::pointer (divider wins, drag keeps I-beam); event_loop.rs sets the pointer every step; a Moved marks dirty only when app.hover_key() changes.
- Tests: pointer_tests.rs, welcome_rule_tests.rs.
- Finish round: removed the unused import and fixed two borrow errors in pointer_tests.rs; moved the `handle_mouse` doc comment in media.rs back onto its function; docs/usage.md "On the welcome screen".
- Existing tests changed because the spec changed behaviour: terminal_right_tests (panel is one row taller, AC-7: height 22 to 23, PTY rows 37 to 38); ui/tests/welcome_tests `a_key_the_user_bound_is_not_taken_by_the_welcome_list` (the bound key shows the Explorer, which now hides the welcome, so the test hides it again, AC-6). welcome_rule_tests `a_third_panel_hides_the_welcome` had a wrong setup (no folder, so search did not open).

## Commands run + result
- `cargo check --workspace --all-targets`: exit 0.
- `cargo test -p vr-ide --lib --tests` with INSTA_FORCE_PASS=1 (qa-artifacts/FIX5-ui/all.log): lib 2258 passed, 0 failed, 11 ignored; other binaries ok; ssh_e2e 8 passed, 7 failed with "/usr/sbin/sshd not found" (not mine: environment).
- `cargo test -p vr-ide --test ssh_sources`: 15 passed. `cargo test -p vr-window`: 138 passed.
- Guard: `cargo fmt --all --check` exit 0; `cargo clippy --workspace --all-targets -- -D warnings` exit 0 (qa-artifacts/FIX5-ui/clippy.log).

## Red proofs (mutation, restored with cp and cmp; logs qa-artifacts/FIX5-ui/red-*.log)
| Mutation | Criterion | Result |
|---|---|---|
| click_target always false | AC-4 hand on a target | 16 pointer tests fail |
| click_target always true | AC-4 I-beam beside it | 14 pointer tests fail |
| dialog and palette branches off | AC-4 modal's own targets | under_a_modal_only_its_own_targets_show_the_hand fails |
| welcome ignores the left column | AC-6 | 2 welcome_rule tests fail |
| MAX_PANELS = 3 | AC-6 panel count | a_third_panel_hides_the_welcome fails |
| panel starts at the editor row | AC-7 | 7 terminal_right tests fail |

## Round 2: D-FIX5-3 and snapshots
- A click that moves the cursor or selection counts: commands/explorer.rs click_target is "a row is there" (the SshClick split is reverted, ssh_click is as in HEAD); changes.rs click_target is any listed line.
- Tests (seen failing first, qa-artifacts/FIX5-ui/red-select.log): pointer_tests::explorer_rows_a_click_only_selects_are_hands (new), the_changes_rows_a_click_selects_are_hands (section header added; renamed).
- Regenerated with INSTA_UPDATE=always, only these five under crates/vr-ide/src/snapshots/: terminal_right render_terminal_panel_right 120x40, 80x24, editor_80x24; divider_hover_right 80x24, 120x40. Each opened: the panel tab bar is on row 0, where the editor tab row is (no file is open in them, so that row shows the folder path on the left); the panel reaches the row above the status line, the editor's last row (seen by the divider line in the divider snapshots).
- Runs: `cargo test -p vr-ide --lib -- pointer_tests divider terminal_right changes explorer` without INSTA_FORCE_PASS 397 passed, 0 failed; `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` exit 0 after the last edit.

## Self-review
- Shape and click share a hit test: dialog (button_at, guard), form (hit_at, disabled), folder picker (hit), menu (item_at), palette/find/search (row_at), Changes (line_at), Explorer (row_at within rows, as handle_mouse), terminal bar (bar_hit), links (hit), media (same rects), tabs (hit_part), welcome (welcome_hit). The order in click_targets.rs follows route_mouse.
- Motion alone: a Moved event marks dirty only when hover_key() changes (menu row, link, command marks, divider, focus, notices); set_pointer runs every step and writes only on a change. Test motion_over_text_does_not_redraw.
- Changes in search.rs, find.rs, explorer.rs, ssh_form.rs: same bounds and branches as before; ssh_form only gained a function; explorer.rs click code is unchanged from HEAD. No click behaviour changed.
- A click that only selects shows the hand (D-FIX5-3); the Changes title row and the room below the rows keep the I-beam.

## Notes for the leader
- AC-6 in the spec already says adds are reached from the Explorer; no palette command was added.
- No hand: status bar, gutter command marks (hover only), text fields.
- commands/terminal.rs got two read-only additions (mark_hovers, bar_click_target).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| click hit tests | handle_mouse of every surface | one helper next to each handler, used by both |
| pointer plumbing | frontend.rs, divider.rs, event_loop.rs, vr-window | added Hand to the existing enums |

## Failure cases
- redraw under a still pointer: test pointer_tests::the_shape_follows_a_redraw_under_a_still_pointer
- pointer leaves the window: test pointer_tests::leaving_the_window_gives_the_i_beam
- plain motion must not redraw: test pointer_tests::motion_over_text_does_not_redraw
- modal covers a target: test pointer_tests::under_a_modal_only_its_own_targets_show_the_hand
- divider wins over hand: test pointer_tests::a_bottom_panels_tabs_are_hands_and_its_grid_and_divider_are_not
- drag over a target keeps the I-beam: test pointer_tests::a_text_drag_keeps_the_i_beam
- hidden welcome has no click/key target: test welcome_rule_tests::the_left_column_hides_the_welcome_and_its_targets
- narrow screen keeps the welcome: test welcome_rule_tests::a_screen_too_narrow_for_the_column_keeps_the_welcome
- right panel with the find box open: test terminal_right_tests::the_find_box_sits_over_the_editor_beside_the_panel
- output changes under a resting pointer: test pointer_tests::a_link_is_looked_up_again_only_after_a_redraw
- kept link answer reused for another cell or tab: test pointer_tests::a_kept_link_answer_follows_the_cell_and_the_tab
- client lifecycle / server / file cases: n-a: no stored data, network or writes added

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status`: only the AC-4/6/7 files, their tests and docs/usage.md |
| BASE-2 | pass | spec AC-4, AC-6 (corrected wording), AC-7; no contract changed |
| BASE-3 | pass | Red proofs table; Quick pass 1 red-then-green |
| BASE-4 | pass | Commands section and Quick pass 1; logs in qa-artifacts/FIX5-ui/ |
| BASE-5 | pass | check, tests and clippy through run-heavy.sh |
| BASE-6 | pass | comments in the diff are English, short, no history |
| BASE-11 | pass | no stash, checkout, restore or reset run |
| BASE-12 | pass | writes only in the worktree and the team workspace |
| BASE-13 | pass | removed only .snap.new files my own runs produced |
| BASE-32 | pass | D-FIX5-3 applied; no new palette command |
| BASE-14 | pass | long runs moved to background tasks; no sleep loop |
| BASE-15 | pass | no process stopped by name; my background tasks ended by themselves |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | these notes, kept across the hand-over |
| BASE-20 | pass | only an unused import removed |
| BASE-23 | pass | click_targets.rs covers each surface route_mouse serves; test the_explorer_adds_a_folder_and_a_connection_without_the_welcome |
| BASE-24 | pass | no git index or history command |
| BASE-25 | pass | guard lines in Commands section, both exit 0 |
| BASE-38 | pass | cargo fmt -p vr-ide -p vr-window; fmt --check clean |
| BASE-47 | pass | welcome::visible and place_terminal_right are the single source for draw, click, keys and spawn size |
| BASE-51 | pass | each mutation undone by cp, `cmp` printed "restored"; Quick pass 1 mutations restored with cp, `cmp` printed "restored" |
| BASE-56 | pass | one helper per click handler; no option added |
| COST-1 | pass | run-heavy.sh on every cargo build and test |
| COST-3 | pass | no sleep or polling loop |
| COST-8 | pass | batched reads and edits |
| COST-13 | pass | helper scripts of the first agent are under qa-artifacts/FIX5-ui/ |
| COST-15 | pass | the five snapshots regenerated once |
| COST-16 | pass | output to logs, only summaries read |
| COST-26 | pass | one vr-ide test run (layout, welcome and pointer are shared) plus targeted mutation runs |
| COST-31 | pass | Failure cases and Self-review sections |
| COST-38 | pass | one check, then the related run the brief asked for |
| AC-4 | pass | pointer_tests, incl. rename field, guarded button, full screen, project results, kept link answer |
| AC-6 | pass | welcome_rule_tests, welcome_tests |
| AC-7 | pass | terminal_right_tests; five snapshots regenerated (Round 2) |

n-a: BASE-7 (no commit in this task) · BASE-8, BASE-17 (no dependency or tool install) · BASE-9, BASE-21, BASE-41 (no input boundary, secret or credential) · BASE-10, COST-4, COST-9 (merged into other rules) · BASE-18 (no agent started) · BASE-22 (no new external name) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-31 (no shared data or container) · BASE-28 (no third-party code) · BASE-29, BASE-40 (no outward system) · BASE-33, BASE-48 (no claim about another system) · BASE-34 (no step blocked by permission; the guard refused inline scripts, the edits were redone with the Edit and Write tools) · BASE-35, BASE-52 (leader) · BASE-36, BASE-55 (desktop app, no apps scope or e2e suite) · BASE-37 (not a defect replayed on the running app) · BASE-39 (no schema) · BASE-42 (no test settings) · BASE-43 (no access rule) · BASE-44 (no client app over a backend) · BASE-45 (criteria are in the spec) · BASE-46, BASE-49 (no runtime walk or installed program used) · BASE-50 (not a verifier) · BASE-53 (no stored value) · BASE-54 (scratch in the given folders only) · COST-2 (developer role only) · COST-5 (no browser or server started) · COST-6, COST-7, COST-19, COST-20, COST-21, COST-24, COST-30, COST-32 (qc or audit) · COST-10, COST-11, COST-28 (no e2e, no flake) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-33, COST-34, COST-35, COST-36, COST-40 (leader) · COST-17 (no generated image) · COST-18 (no run failing for the environment from its start) · COST-23 (runs under 10 minutes each) · COST-25, COST-39 (no load generator or leftover process) · COST-37 (worktree target given by the brief)

## Quick pass 1
Base 2c57a55c; review minors 1-3 (minor 4 left as is).

Changes:
- click_targets.rs: the label of an editor-strip terminal tab whose rename field is open is not a hand (its close button still is).
- links.rs: `Links.asked` keeps `click_target`'s last (cell, answer); `frame_start` clears it, so the lookup (/proc, disk) runs once per cell and drawn frame, not once per event-loop step. Motion changes the cell; a modifier change, output, scroll or tab switch redraws.
- pointer_tests.rs: rename field, full-screen SSH tab bar, guarded button, project search result, kept link answer (redraw; cell and tab). divider.rs and commands/terminal.rs are unchanged.

New states: `Links.asked` (cached value). Cleared on every frame; keyed by cell; ctrl is checked before it is read. A change on disk with no redraw (the linked file removed) keeps the hand until the next frame; the click re-checks.

Commands and output:
- Before the source change, `cargo test -p vr-ide --lib -- pointer_tests` (first qp1-red.log run): 22 passed, 3 failed: rename field (Hand, want Text), link redraw (Text, want Hand: looked up again), project search (the test itself never pressed Enter; fixed in the test).
- Red by mutation (red-qp1-branches.log, 21 passed 5 failed): guard check removed -> a_guarded_button_is_a_hand_only_after_its_guard; `full_screen` arm removed -> the_tab_bar_of_a_full_screen_ssh_tab_is_a_hand; Project arm false -> project_search_results_are_hands; kept answer ignoring the cell -> a_kept_link_answer_follows_the_cell_and_the_tab (and a_link_is_a_hand_only_while_ctrl_is_held).
- Kept answer never cleared (red-qp1-clear.log, 24 passed 2 failed): both kept-answer tests.
- After restore: `cargo test -p vr-ide --lib -- pointer links click_targets divider` 88 passed, 0 failed; `cargo fmt --all --check` exit 0; `cargo clippy --workspace --all-targets -- -D warnings` exit 0.
