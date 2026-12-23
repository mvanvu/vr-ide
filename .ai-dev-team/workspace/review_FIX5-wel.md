# Verify T WEL — a hidden welcome screen hides its whole panel

Tree: .worktrees/wel (team/wel, base c039c268, uncommitted; `git diff HEAD | sha1sum` = 0d721e8fa119aca7e497c5303820e285c057be95, same at start and end).
Engine: ratatui TestBackend through `ui::render` in a copy under qa-artifacts/WEL-qc/ (copy and target removed). Tools used: Bash, Read/Write, cargo via run-heavy.sh. No browser (TUI), no window build.

## Files read
| File (crates/vr-ide/src unless noted) | Status |
|---|---|
| app.rs | read (whole diff) |
| app_tests.rs | read |
| changes_tests.rs | read |
| commands/explorer.rs | read |
| commands/terminal.rs | read |
| divider_tests.rs | read |
| explorer_git_tests.rs | read |
| explorer_icon_tests.rs | read |
| explorer_menu_tests.rs | read |
| explorer_tests.rs | read |
| explorer_tree_tests.rs | read |
| popup_cards_tests.rs | read |
| terminal_right_tests.rs | read |
| ui/layout.rs | read |
| ui/mod.rs | read |
| welcome_rule_tests.rs | read |
| workspaces_section_tests.rs | read |
| docs/usage.md | read |

## Rule check T WEL
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | every hunk is layout, focus, their tests or one docs paragraph |
| BASE-2 | pass | no contract or session format change; session.rs not in the diff |
| BASE-3 | pass | qa-artifacts/WEL/red.log: 8 failed, 7 passed |
| BASE-6 | pass | rule-checks.sh comments: 16 lines tagged `other`, read; none tells history |
| BASE-9 | pass | no new input, file or process path |
| BASE-16 | pass | reuses `stand_in`/`unseen_focus` and `cards`; no duplicate helper |
| BASE-23 | pass | entry paths: close by command, editor terminal removed, terminal toggle, focus commands (probe focus_paths, flows); session restore goes through the same draw |
| BASE-32 | pass | D-FIX5-20 matches the renders (terminal fills, left column alone fills the width) |
| BASE-51 | pass | own experiments made only in the copy, not in the worktree |
| COST-26 | pass (own runs) | qc ran probes plus the brief's filters only: 310 passed / 1 ignored, and 277 passed |
| AC-6 | pass | probe `renders`: with the editor hidden, every cell above the notice row belongs to the side column or the panel, at all sizes; `flows`, `focus_paths` |
| AC-7 | pass | right panel: y=0, height up to the notice row, tab bar on row 0 |
| USER-13 | pass | layout and focus decided in code |
| USER-21 | pass | added diff lines name no project, host, account or company |
| USER-22 | pass | the removed test helper `editor_is_blank` has 0 hits |
| USER-25 | pass | docs/usage.md paragraph is plain and short |

## Findings

### [minor] app.rs:1793-1799 (`leave_hidden_editor`) — keys can leave the terminal after the user has been typing in it
Scenario: explorer + terminal, no tab, the focus is moved to the terminal automatically. The user types in the terminal (keys do not clear `unseen_focus`), then narrows the window until the side column disappears (about 20 columns). The welcome screen comes back, and the next key goes to the welcome screen, not the terminal. Probe: `narrow then key: focus=Editor`. The same happens for content that arrives with no command or press (`async open then tick: focus=Editor`); I found no product path for that second case.
Expected: once a key has been delivered to the stand-in part, that part keeps the keys, for example by dropping the pair at that point.

### [minor] welcome_rule_tests.rs, `every_screen_size_draws_a_hidden_editor` — the palette step opens no palette
Scenario: `run(&mut app, "palette.open")` is not a command. The frame only shows `unknown command "palette.open"`, so the test never draws the palette over a hidden editor.
Expected: open it with `crate::commands::palette::open`. The behavior itself is fine (probe `palette_and_later_focus`).

## Evidence (qa-artifacts/WEL-qc/: wel_probe.rs, probe.log, probe2.log, filters-*.log)
- Sizes 120x40, 80x24, 40x12, 30x3, 20x4, 12x3, 10x2, 1x1: right terminal, bottom terminal, explorer alone, changes alone, search, palette, a dialog, explorer menu, notice. No panic, and no uncovered cell when hidden. Under 3 rows, or with no side column, the editor part is not hidden and the welcome rules apply.
- Project search open: the editor part stays (the find box lives in it), with or without a tab. The harness did not fill in result rows, so the with-results render is not proven by eye. The hidden condition depends only on the box being open.
- Sizes: after open, grow/shrink while filled, and close, the layout equals the earlier one, dragged width included. The session snapshot keeps width_percent 33, height_percent 27 and the position, both shown and hidden.
- Focus: never `Editor` on a hidden part after focus.editor, focus.cycle, explorer.focus, changes.toggle, file.new, terminal toggle, palette Esc, hover or scroll. No cell exists for a hidden part to be clicked.
- PTY resizes (real /bin/sh, 5 frames per step): spawning over a hidden editor gives the right grid at once. Opening and closing a file give exactly one resize each. Hide and show give none.
- Older view tests (item 5): the added editor tab keeps the earlier column width, and assertions and snapshots are unchanged. The `break` in the divider close-mark loop still requires `closed >= 5`. None was weakened.
- Not run: full suite and clippy (batch gate), window-feature build, a live terminal session.

## Notes for the leader (not findings)
- Esc in the explorer or changes list with a terminal shown now lands on the terminal, because there is no editor to return to.
- With search open and no tab, the area under the search box stays empty by design. The developer's notes state it as a condition, not as a `D?`.
- The developer's notes show a whole `vr-ide --lib` run and a clippy run for one task and have no COST rows. That is the leader's DONE gate (COST is self-attested).

QC_PASS WEL

## Re-check quick pass 1

Tree: .worktrees/wel, uncommitted, `git diff HEAD | sha1sum` = 81a2b4df10c7bb3b9727fd5a60b10992ad19d4d6. Read-only review, no test run.

### Files read
| File (crates/ unless noted) | Status |
|---|---|
| vr-ide/src/app.rs | read (diff; input routing, stand-in and restore code) |
| vr-ide/src/welcome_rule_tests.rs | read (diff) |
| vr-ide/src/ui/mod.rs, ui/layout.rs, commands/explorer.rs, commands/terminal.rs | read (diff) |
| vr-window/src/app.rs | read (IME and key event delivery, excerpt) |
| $TEAM_WS/04_dev_WEL.md, qa-artifacts/WEL-q1/red.log | read |

### Findings
- Finding 1 (keys leave the terminal after typing): fixed. Keys and pastes both pass `input_to_drawn_part`, which calls `settle_in_stand_in` before any routing, so terminal, explorer and changes are all covered. Release and super/hyper keys and an ignored Enter on a modal return before it. Dialog, folder picker, palette, menu and SSH form are excluded by `modal_open`. A command key that moves the focus was already clearing the pair in `run_command`. An explorer key that opens a file sets `Focus::Editor` after the settle, so the command's choice stands. Committed IME text arrives as a key or paste; composition alone (`ime_input`) settles nothing. With the find box open the editor part is not hidden.
- Finding 2 (palette step opened no palette): fixed. The test calls `commands::palette::open` and asserts `Focus::Palette` and `palette.is_some()`, so it fails without an open palette (the red log shows the old step failing).
- Older small-window mechanism: unchanged. The settle needs `layout.editor_hidden` and the pair `(Editor, focus)`.
- Hidden focus: settling only clears the pair and never moves the focus. A later resize that hides the settled part is handled by the existing stand-in path on the next key.
- New findings: none.
- Notes, not findings: (a) the one key that goes through the redirect branch of `input_to_drawn_part` (app.rs:1816-1821, focus still on the hidden editor part, only between two batched keys) is delivered without settling, and the next key settles it; (b) Esc that only dismisses a notice while the explorer stands in also settles. Neither has a practical effect.

### Rule check T WEL
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | the quick pass adds one method, one call and tests |
| BASE-3 | pass | qa-artifacts/WEL-q1/red.log, delivered-key and palette tests failing before the fix |
| BASE-6 | pass | new comments state behavior only |
| BASE-16 | pass | reuses `modal_open` and `unseen_focus`; no duplicate |
| BASE-32 | pass | D-FIX5-20 behavior unchanged |
| AC-6 | pass | layout and hidden rule untouched by the quick pass |
| USER-13 | pass | focus decided in code |
| USER-21 | pass | no project, host, account or company name in the added lines |

APPROVED WEL quick pass 1
