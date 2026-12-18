# FX2 Changes review: a late diff answer steals focus; + 4 minors

Worktree `.worktrees/fx2` (team/fx2 from master c79b7d4c). Side fe. Packs: BASE, COST, REAL, EASE + USER-5/13/21/22/25, design_taste.

## Files
crates/vr-ide/src/changes.rs
crates/vr-ide/src/changes_tests.rs
crates/vr-ide/src/app.rs
crates/vr-ide/src/commands/explorer.rs
crates/vr-ide/src/ui/changes_view.rs
crates/vr-ide/src/ui/editor_view.rs
crates/vr-ide/src/ui/tabs.rs
crates/vr-ide/src/ui/explorer.rs
crates/vr-ide/src/git.rs

## What changed, per finding
- MAJOR (late diff answer steals focus) — `changes.rs`: `open_diff` records where the keys are (`KeysAt`: focus, active tab, `App::input_count`). `show_diff` asks `may_take_keys`: nothing modal open (`App::modal_open`: dialog, folder picker, palette, right-click menu, SSH form) AND (the list has the keys while shown, OR the diff tab is active with the keys, OR the keys are still exactly where they were at the request with no input since — the palette's "Changes: Open Diff" from the editor). Otherwise the diff tab is made or refilled in the background: no `set_active`, no focus change. The answer-id check (newest request wins) is unchanged. `App::modal_open` is the expression `route_key` already used for "modal", now shared by both.
- minor a — `commands/explorer.rs`: `focus_cycle` goes Editor/FindBar → CHANGES list while it is shown (whether or not `explorer.visible`), and the list hands on to the terminal like the explorer does; `created()` (new folder) gives the keys to `side_focus` = the list when shown, else the explorer.
- minor b — `app.rs` `read_only_warning`: the diff tab's warning uses `changes::diff_tab_name` (`± <file>`), the same name the tab strip shows; `ui/tabs.rs` now calls that one function (name now sanitized for control characters, same as the header line).
- minor c — `ui/changes_view.rs`: unfocused cursor row uses `Theme::list_idle` (X3), file names take the explorer's git status colour (X1) through `ui::explorer::git_tint` (made `pub(crate)`) and `Change::row_git` (a missing modified file reads Deleted, as its letter); the focused cursor row keeps the selected-row foreground, as in the explorer. `git.rs`: the FileStatus → RowGit table moved into `RowGit::of`, used by `GitState::row_git` and the list.
- minor d — `ui/editor_view.rs`: chose "not drawn on the diff tab": `on_diff` (active view titled `DIFF_TITLE`) turns off the bracket box, the current block, indent guides and the blank-line guide carry. The diff line backgrounds use the same `on_diff`.

## Decisions taken (user away)
- D? (FX2) a late answer also comes forward when the keys are still where they were at the request and nothing was typed or clicked since (`input_count` equal); this keeps "Changes: Open Diff" from the palette bringing the diff up. Any input in between leaves it in the background.
- ~~D? (FX2) a new folder made while the CHANGES list is shown gives the keys to the list~~ — withdrawn in fix round 1 (contradicted D-UX4-16): the explorer takes the column back.
- D? (FX2) minor d: guides and bracket box are not drawn on the diff tab (rather than offset by one column).
- Not changed: the terminal rename field (it takes the keys it uses before the editor, so a diff coming forward under it cannot reach Keep/Revert) and `terminal.rs leave_full` (restores Explorer only when it was the saved focus; not in the findings).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| "is a modal open" | `app.rs route_key` | extracted the existing expression to `App::modal_open`, used by route_key and changes |
| "did the user do anything since" | `grep input_count` | reused `App::input_count` (keys, pastes, mouse presses) |
| status colour of a name | `ui/explorer.rs git_tint` | reused (pub(crate)) |
| FileStatus → RowGit | `git.rs GitState::row_git` | moved into `RowGit::of`, shared |
| fake terminal tab in tests | `terminal_tests::fake_tab` | reused |
| new-folder answer in tests | `commands::explorer::answer_new` (cfg(test)) | reused |

## Failure cases
- late diff answer while the terminal has the keys: test `changes_tests.rs::late_diff_answer_leaves_the_terminal_its_keys`
- late diff answer while the palette is open: test `changes_tests.rs::late_diff_answer_under_the_palette_stays_in_the_background`
- late diff answer while a dialog is open: test `changes_tests.rs::late_diff_answer_under_a_dialog_stays_in_the_background`
- Keep/Revert reachable by a stray key after any focus change: the terminal and palette tests type `k` and `r` after the answer (`stray_keys_keep_and_revert_nothing`: no keep, rows unchanged, no Revert confirm); the editor case: `diff_asked_with_no_input_since_comes_forward` (a key typed before the answer keeps the active tab)
- focus checks that miss SSH places: the check runs on the UI thread and does not depend on the place; test `changes_tests.rs::ssh_late_diff_answer_leaves_the_terminal_its_keys`
- answer while the list or the diff tab still has the keys: existing `enter_opens_the_diff_with_line_kinds`, `only_the_latest_diff_is_shown` and every `open_diff_of` user (pass)
- answers out of order: existing `only_the_latest_diff_is_shown` (id check kept)
- snapshots changed beyond the changes list and the diff tab: none changed — `snapshot` filter in the related run passes with no `.snap.new`
- app to background / disposed screen / sign-out / double tap / growing queues: n-a (TUI view with one pending diff request; a repeat open replaces the request id)
- server/API, files and shared data: n-a (no write path touched; Keep/Revert code unchanged)

## Tests added (crates/vr-ide/src/changes_tests.rs)
- `late_diff_answer_leaves_the_terminal_its_keys` — focus and active tab stay, diff tab filled in the background, second late answer refills it, `k`/`r` reach nothing
- `ssh_late_diff_answer_leaves_the_terminal_its_keys` — same on an SSH place
- `late_diff_answer_under_the_palette_stays_in_the_background` — palette keeps focus and keys; Esc returns to the list; active tab unchanged
- `late_diff_answer_under_a_dialog_stays_in_the_background` — Revert confirm stays, focus stays in the list, Esc cancels, file untouched
- `diff_asked_with_no_input_since_comes_forward` — palette-style request from the editor comes forward; a key typed before the answer keeps the active tab
- `edit_in_the_diff_tab_names_the_tab_as_shown` — warning starts `± a.txt:`, no `changes-diff`
- `focus_next_part_goes_to_the_changes_list_where_it_is_drawn` — Editor → Changes → Editor; Changes → Terminal with a terminal
- `new_folder_made_while_the_list_is_shown_gives_the_list_the_keys` — focus Changes; Delete asks to trash nothing
- `list_rows_follow_the_explorer_selection_and_status_colours` — focused cursor row `list_selected`, untracked name `git_name_ok`, unfocused cursor row `list_idle` + modified name `warning`
- `diff_tab_draws_no_indent_guides_and_no_bracket_box` — no `│` and no `bracket_match` background in the editor area of a diff of indented code with the cursor after `(`

## Red proof (BASE-51)
Originals copied to `$TEAM_WS/qa-artifacts/FX2/orig/`; one combined mutation run (`qa-artifacts/FX2/red.log`): `take = true || may_take_keys(app)`; focus_cycle Changes arm removed + `created` → `Focus::Explorer`; warning back to the internal title; `list_idle` → `selection` and the tint guard → `if false`; editor `on_diff` checks removed. Result: 10 failed (all 10 new tests), 41 passed. Each failed on its own assertion, e.g. `guide at 24,3: … 3     │   │x();`, `["changes-diff: read-only (generated by vr-ide)"]`, palette test at `assert_eq!(app.focus, Focus::Palette)`. The colours test failed first on the tint assertion (u.txt fg); the `list_idle` swap sits under the later assertion of the same test and was not separately shown red. Restored with `cp` and `cmp` (all 5 files identical).

## Commands run + result
- `run-heavy.sh cargo check --workspace --all-targets` — `Finished dev profile … in 38.29s`, no warnings
- `run-heavy.sh cargo test -p vr-ide changes` (first green try) — 68 passed, 1 failed (test assumed explorer.visible; the fixture hides it → the test sets it, as the finding's state); fixed
- `run-heavy.sh cargo test -p vr-ide -- changes explorer editor_marks snapshot focus read_only tabs git_tests palette` — `test result: ok. 504 passed; 0 failed` (lib) + doc/other targets ok (`4 passed … 40.00s`, `1 passed`)
- rustfmt (edition 2024) on the 8 changed .rs files only; `--check` clean
- clippy: `cargo clippy -p vr-ide --all-targets -- -D warnings` stops in `crates/vr-window/src/font.rs:439` (collapsible_if, not a file of this row); `cargo clippy -p vr-ide --no-deps --all-targets -- -D warnings`: 5 lints, none in a changed line or file of this row — `commands/terminal.rs:2871` collapsible_if, `theme.rs:590` and `theme.rs:1004` single-element for, `ui/mod.rs:143` items after test module, `app_tests.rs:981` match for equality (gate reds on master, other rows); no lint in changes.rs, changes_tests.rs, app.rs, commands/explorer.rs, git.rs, ui/changes_view.rs, ui/editor_view.rs, ui/explorer.rs, ui/tabs.rs

## Snapshots changed
none

## Self-review
- Every path that shows a diff goes through `show_diff` → `may_take_keys`; `open_diff` is the only request path (Enter, click, `changes.open`), all record `diff_from`.
- Background fill never calls `set_active`, so an editor-strip terminal keeps the editor area and a palette/dialog keeps its keys.
- Diff tab being active but unfocused (terminal has keys) and its content replaced: the header line names the new file; `k`/`r` only act once the user moves the keys into the tab.
- `KeysAt` compares focus, active index and input count: a tab closed/opened in between changes `active` or `input_count`, so a stale equal is not possible without no input at all.
- Changes list colours: focused cursor row keeps `list_selected` fg (as explorer); letter and folder stay dim. design_taste: accent only on the focused row, grey when unfocused, nothing added to the diff tab.
- Out of scope noticed: `vr-window/src/font.rs:439` clippy collapsible_if on master.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to the row's files plus ui/tabs.rs, ui/explorer.rs, git.rs (shared name/tint/status helpers, see Reuse); round 1: the 8 files in Fix round 1 → Files only, font.rs reverted to base; round 2: the files of R1-1..R1-3 plus `i18n/en.toml`, `i18n/vi.toml` (the notice R1-2 asks for) and `vr-window/src/input/ime.rs` + `ime/tests.rs` (named by R1-3); palette.rs untouched; round 3: `changes.rs`, `changes_tests.rs` and the two input handlers of `app.rs` the design names, nothing else |
| BASE-2 | pass | no contract change; DIFF_TITLE and changes.* commands unchanged |
| BASE-3 | pass | 10 tests; red proof in qa-artifacts/FX2/red.log (10 failed); round 1: 5 tests, red in qa-artifacts/FX2/red1.log, green in related2.log and final2.log; round 2: 6 tests (Tests for the gate (round 2)), red/green by reading (Red proof (round 2)), runs at the batch gate (COST-38); round 3: 9 tests (Tests for the gate (round 3)), each red on 1e234bf7 and green on the final code by reading (Red proof (round 3)), run at the batch gate |
| BASE-4 | pass | trimmed outputs under Commands run; round 2: Commands run (round 2) |
| BASE-5 | pass | cargo only via run-heavy.sh |
| BASE-6 | pass | comments in English, describe behaviour only (changes.rs may_take_keys doc, editor_view.rs on_diff) |
| BASE-9 | pass | diff_tab_name sanitizes the file name (changes.rs diff_tab_name) |
| BASE-10 | pass | related filters only (changes explorer editor_marks snapshot focus read_only tabs git_tests palette) |
| BASE-14 | pass | check, tests, clippy ran as background tasks, read once; round 2: the one cargo check ran as a background task, log read once (check2.log); round 3: the same (check3.log), no polling |
| BASE-15 | pass | no process stopped |
| BASE-16 | pass | Reuse table; round 1: `take_side_column` shared by `show_and_focus` and `created`, `KeysAt`/`keys_unmoved` shared by changes and explorer; round 2: `take_side_column` holds the focus retarget for every caller, the swap rule reuses `may_take_keys`/`keys_unmoved`, the IME decision follows `ImeInput::take_cancel_request`'s take-once pattern, tests reuse `stray_keys_keep_and_revert_nothing`, `ask_diff`, `open_diff_of`, `new_folder`, `Server::link`; round 3: `diff_gets_keys` uses the `prev_focus` expression of `terminal::focus_slot` / `has_focus`, `diff_drawn` uses `terminal::shown_editor`, `list_drawn` uses `terminal::full_screen`, the notices reuse `changes.nothing` and `name_swapped_file`; tests reuse `swap_under_the_keys_names_the_file_first`, `stray_keys_keep_and_revert_nothing`, `fake_terminal`, `TermTab::fake_editor` |
| BASE-19 | pass | notes created before the first edit, progress lines added |
| BASE-20 | pass | round 1 removed `side_focus` (no caller). Round 2 removed the runner's three `ime_input` calls, its `held` local and the `Ime` import, and `created()`'s `\|\| focus == Changes` clause. `grep -rn "ime_input" crates` finds only the trait default, `WindowApp`, `App::ime_input`, the runner's single forward and the tests. `grep -n "Ime" crates/vr-window/src/app.rs` finds only the fully qualified `winit::event::Ime::Enabled` in `resets_ime` and the `WindowEvent::Ime` arm; the check compiles with no unused-import warning. Round 3 removed the `swapped` local and the `KeyCode::Char('k' \| 'r') if swapped` arm of `handle_diff_key` (the check runs in `target()`); `name_swapped_file` keeps one caller; check3.log has no dead-code warning |
| BASE-22 | pass | names follow local style (`may_take_keys`, `side_focus`, `RowGit::of`); round 2: `swapped`, `name_swapped_file`, `take_activity` (as `take_cancel_request`) |
| BASE-23 | pass | every diff request path (Enter, click, changes.open) goes through open_diff/show_diff; local + SSH tests; round 2: every key path into the list checks `shown` (route_key), both savers of a list focus are retargeted (focus, palette prev_focus), the swap mark guards the only k/r path of the diff tab (handle_diff_key); local + SSH tests; round 3: every way into Keep/Revert goes through `target()` (table "Callers walked": list keys, diff keys, palette, keymap chord in any part, `[terminal]` chord), by key and by command on local and SSH places |
| BASE-24 | pass | no git add/commit/stash |
| BASE-25 | pass | related run + clippy (vr-ide --no-deps) + rustfmt --check on changed files; round 1: `cargo clippy -p vr-ide -p vr-window --all-targets -- -D warnings` clean with master bef77727 lint fixes overlaid (clippy5.log), rustfmt --check clean on the 8 files; round 2: the profile guard (`cargo fmt --all --check && cargo clippy …`) is a cargo command and waits for the batch gate (USER-20 amended, COST-38); `rustfmt --edition 2024 --check` on the 7 changed .rs files → `check=0`; round 3: `rustfmt --edition 2024 --check` on the 3 changed files clean, the cargo guard waits for the batch gate (USER-20) |
| BASE-32 | pass | D-UX4-8/12/16/20 Keep/Revert rules untouched (revert/keep code unchanged); D-UX4-13 guides kept everywhere but the diff tab; round 1: D-UX4-16 restored, a new folder takes the column back (new_folder_made_while_the_list_is_shown_takes_the_column_back); round 2: D-UX4-16 kept (the column change is unchanged, only where the keys go when it happens), Keep/Revert bodies unchanged; round 3: D-UX4-16 and D-UX4-8 untouched (`take_side_column`, `created`, `rebuild`, `refresh` not edited), `keep_change` and `ask_revert` unchanged |
| BASE-35 | pass | USER rows below |
| BASE-37 | pass | the defect is replayed through App::handle_key in tests (late answer after focus change); round 2: R1-1 and R1-2 replayed through App::handle_key (palette Esc, list Esc, `k`/`r`) on local and SSH places; round 3: R2-1 replayed through `App::run_command` after `palette::close` (what Enter on the palette row and a keymap chord do), local and SSH; H3 and H4 through `App::handle_key` |
| BASE-38 | pass | rustfmt on the 8 changed files only; round 2: rustfmt on the 7 changed .rs files only, `git status` shows no other file changed; round 3: rustfmt on the 3 changed files only, `git status --short` lists only those |
| BASE-46 | pass | green run after restoring the mutations on the final code; round 2: green waits for the batch gate (COST-38), compile proven by check2.log; round 3: the same, check3.log (run on the final code, nothing edited after it) |
| BASE-51 | pass | qa-artifacts/FX2/orig copies, `cmp` identical after restore; round 1: orig1 copies and clippy-orig copies restored by cp, cmp identical; round 2: no mutation or debug line made (red proof by reading, COST-38); round 3: none made either, the pre-edit copies equalled 1e234bf7 by `cmp` and were removed |
| BASE-54 | pass | target and logs under qa-artifacts/FX2 |
| BASE-56 | pass | one predicate + three `if take` guards; no new state machine; round 2: one bool on the shown diff, one Option<bool> in ImeInput, two retargets and one `shown` check — only what R1-1..R1-3 ask; round 3: one bool on the view, four small predicates and two input hooks — the design's three items; H5 and the no-cells frame left alone |
| COST-1 | pass | run-heavy.sh for check/test/clippy; round 2: the cargo check through run-heavy.sh |
| COST-3 | pass | background tasks, no polling loops |
| COST-5 | pass | nothing left running (all background tasks completed); round 2: the check task ended (exit 0), nothing started since; round 3: the check task ended (exit 0), nothing started since |
| COST-8 | pass | edits batched per file; round 3 edit methods: the Edit tool for `changes.rs`, `app.rs` and the helpers of `changes_tests.rs`, one shell `cat >>` append of the new tests at the end of `changes_tests.rs` (new text only, no old text re-typed), rustfmt on the three files; reads batched several ranges per command |
| COST-9 | pass | no process started outside cargo |
| COST-10 | pass | related set covers changes, explorer, editor marks, tabs, snapshots; round 2: related set for the gate listed under Tests for the gate (round 2) |
| COST-15 | pass | no snapshot regenerated (none changed) |
| COST-16 | pass | trimmed outputs only |
| COST-26 | pass | related tests only, no full suite |
| COST-31 | pass | Failure cases written before code; Self-review section; round 1: Failure cases (round 1) each with a test, New states (round 1) listed; round 2: Failure cases (round 2) written before code, each `test` or `n-a`; New states (round 2) lists `DiffShown.swapped`, "list hidden while a saved focus points at it" and `ImeInput.activity`; round 3: Failure cases (round 3) each `test` or `n-a`, written before the code; New states (round 3) lists `ChangesView::diff_had_keys` and `target()` with no drawn file |
| COST-38 | pass | round 2 (build_mode batch): code + tests written, only the profile check ran (`run-heavy.sh cargo check --workspace --all-targets` → `Finished dev profile … in 51.99s`, no warning, CHECK=0, qa-artifacts/FX2/check2.log); tests listed under Tests for the gate (round 2); red proof by reading; round 3: the same — code + tests, then only `run-heavy.sh cargo check --workspace --all-targets` → `Finished dev profile … in 2.56s`, exit 0, no warning (check3.log); tests listed under Tests for the gate (round 3) |
| REAL-3 | pass | changes list follows the explorer's conventions (list_rows_follow_the_explorer_selection_and_status_colours) |
| REAL-4 | pass | only existing theme tokens (list_idle, list_selected, warning, git_name_ok/error) |
| REAL-8 | pass | warning names the tab `± a.txt`, not the internal id (edit_in_the_diff_tab_names_the_tab_as_shown); round 2: the swap notice names the file the tab shows (`changes.swapped`, en + vi) |
| EASE-4 | pass | stray keys after a focus change cannot Keep/Revert (late_diff_answer_* tests); round 1: also after a list cursor move, a late SSH new-folder answer and an IME composition (round-1 tests); round 2: palette restore to a hidden list (SSH test), any route to a hidden list (guard test), another file's diff swapped under the keys (local + SSH tests); round 3: Keep and Revert pick their file in one place for every route (`target()`): a swapped diff is named first by key, palette and chord (tests 1a–2b), a list that is not drawn and a diff tab under a strip terminal are never acted on (tests 3–5), a diff tab that got the keys unasked is named first (test 6); the mouse has no Keep/Revert target |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | pass | no key added or changed (keymap untouched) |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | focus ownership decided in code (may_take_keys); round 2: where the keys go when the list hides and whether a k/r acts after a swap are decided in code (take_side_column, DiffShown.swapped); round 3: which file a Keep or Revert acts on, and whether it acts or only names the file, is decided in `target()` for every route |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | tests use temp fixtures and generic names (a.txt, a.rs, made); round 2: made, made2, c.txt, v/vi/x/y/z preedits |
| USER-20 "Rust builds never run per task … each task may run ONE queued compile check (cargo check --workspace --all-targets through run-heavy); no other cargo command per task; the single build + test gate per batch is unchanged." | pass | round 2: only the one queued `cargo check --workspace --all-targets` ran (check2.log); no test, clippy, build or other cargo command. Round 3: only the one queued `cargo check --workspace --all-targets` (check3.log); red/green by reading. History: round 1 ran `cargo test` (related filters, vr-window) and `cargo clippy` because the leader brief asked to verify the 5 tests, the related suites and clippy; the brief described USER-20 as "tests prove behaviour, no loosened oracle", which is not its text in user-rules.md. On that reading: no oracle loosened, round 0 folder test replaced by one asserting D-UX4-16. Leader to confirm. |

n-a: BASE-7 (no commit in this task) · BASE-8, BASE-17, BASE-28 (no dependency or toolchain change) · BASE-11, BASE-12, BASE-13, BASE-50 (own worktree only) · BASE-18 (no sub-agents used) · BASE-21, BASE-41 (no secrets or credentials) · BASE-26 (no rewrite) · BASE-27, BASE-30 (temp fixtures dropped by tests) · BASE-29, BASE-40 (no browser, no outward writes) · BASE-31, BASE-33 (no containers or deploy target) · BASE-34 (no step denied) · BASE-36 (single app) · BASE-39 (no schema) · BASE-42, BASE-55 (no new runner or e2e suite) · BASE-43 (no access change) · BASE-44 (fakes unchanged: fake terminal tab, SSH server fixture reused) · BASE-45 (no AC-n in the brief) · BASE-47, BASE-53 (no fixed or stored value changed) · BASE-48, BASE-49 (no external state read) · BASE-52 (leader rule)
n-a: COST-2, COST-27, COST-29, COST-30, COST-33, COST-34, COST-35, COST-36, COST-40 (leader / reviewer rules) · COST-4, COST-18, COST-19 (no full suite) · COST-6 (no audit) · COST-7 (no data pages to inspect) · COST-11, COST-25 (no e2e or load) · COST-12, COST-13 (no scripts or requests) · COST-14 (no CI wait) · COST-17 (no generated images) · COST-20, COST-21 (not a verifier) · COST-22 (target dir in qa-artifacts, not the worktree) · COST-23 (runs under a minute) · COST-24 (one target dir) · COST-37, COST-39 (shared build output and wrapper clean-up are the leader's and run-heavy.sh's; the check used the brief's target dir and left nothing running) · COST-28 (no flake seen) · COST-32 (no qc env)
n-a: REAL-1, REAL-2, REAL-5, REAL-6, REAL-7, REAL-9, REAL-10, REAL-11, REAL-12, REAL-13 (no new screen, copy, icon, motion, scroll or design source; existing list restyled with existing tokens)
n-a: EASE-1, EASE-2, EASE-3, EASE-5 (no new screen or task flow; no UI spec per USER-3)
n-a: USER-22 (nothing removed) · USER-25 (no user doc changed)


## Fix round 1
Base 8ef70432 (team/fx2). Findings from review_FX2.md (CHANGES_REQUESTED).

### Failure cases (round 1)
- answer for a.txt after the list cursor moved to b.txt, then `k`: test changes_tests.rs::late_diff_answer_after_the_cursor_moved_leaves_the_list_its_keys
- the same with the diff asked from the palette, then the list opened and moved in: covered by the same rule (cursor not on the asked row, keys moved) — same test's second half
- new folder answered late on an SSH place while the user types in the editor: test changes_tests.rs::ssh_late_new_folder_leaves_the_keys_where_the_user_types
- new folder answered at once while the list is shown (D-UX4-16): test changes_tests.rs::new_folder_made_while_the_list_is_shown_takes_the_column_back
- IME preedit opened after the diff was asked (nothing reaches the app as a key): test changes_tests.rs::diff_answer_during_an_ime_composition_stays_in_the_background
- IME composition already open when the diff is asked (click on a row): same test, second half
- the window frontend passes IME activity to the app: test window_frontend_tests.rs::ime_activity_counts_as_input
- Keep/Revert reachable by a stray key after a focus or cursor change, local and SSH: the tests above type `k`/`r` after the answer

### What changed (round 1)
- `crates/vr-ide/src/app.rs`: `KeysAt` (focus, active tab, input count) moved here from `changes.rs` as a shared type; `App::keys_at()`, `App::keys_unmoved(from)` (equal and no composition open); field `composing`; `App::ime_input(composing)` counts one input and records whether a composition is open.
- `crates/vr-ide/src/changes.rs` `may_take_keys`: the "focus is in the list" shortcut is gone. The answer takes the keys only when the diff tab is active, or the keys are unmoved since the request (`keys_unmoved`). A list cursor move is an input, so the answer then stays in the background and `k`/`r` act on the cursor row.
- `crates/vr-ide/src/commands/explorer.rs`: `answer_new_at` records `keys_at()` when the name is answered; `created()` for a folder shows the explorer in the side column (`changes.shown = false`, D-UX4-16) and selects the new folder; it gives the explorer the keys only if `keys_unmoved(from)`, or if the keys were in the list it replaced. `side_focus` removed (no caller left).
- `crates/vr-window/src/app.rs`: `WindowHandler::ime_input(composing)` (default no-op); the runner calls it on every IME event but `Enabled`, on a key the IME held while composing, and when focus loss drops a composition.
- `crates/vr-ide/src/window_frontend.rs`: `WindowApp` forwards `ime_input` to the app.
- Test helper: `remote_git_tests.rs` `Server::link()` (cut/heal the helper link for the late SSH answer).

### Red proof (round 1)
Stubbed `ime_input` (no-op), old `may_take_keys` and `created()`: all 5 new tests failed — `qa-artifacts/FX2/red1.log` (focus Editor≠Changes, Changes≠Explorer, Changes≠Editor, input count 0≠1, active tab moved under IME). After the fix: 5/5 pass — `qa-artifacts/FX2/green1.log`.
- Continued after hand-off: `crates/vr-ide/src/commands/explorer.rs` `take_side_column()` split out of `show_and_focus()` (explorer visible, list hidden, loaded, redraw); `created()` and `show_and_focus()` both call it, so the D-UX4-16 column change is written once.
- `crates/vr-window/src/font.rs`: reverted to 8ef70432. The round-1 edit was only the collapsible_if lint fix that master already has (bef77727, different form); keeping it would conflict at merge. FX2 does not need it.

### Per finding
- major 1 (list cursor moved → `k`/`r` act on the diff's file): fixed — `may_take_keys` drops the list shortcut; with the cursor moved (an input) the answer stays in the background and `k` keeps the cursor row. Test `late_diff_answer_after_the_cursor_moved_leaves_the_list_its_keys` (Enter on a, Down to b, answer, `k` keeps b; second half: asked from the editor, list opened and moved, `k` keeps the cursor row).
- major 2 (`created()` gives the keys to the list; D-UX4-16): fixed — a new folder always takes the side column back for the explorer and selects the folder; the keys move there only if unmoved since the name was answered, or if they were in the list the explorer replaced; never `Focus::Changes`. Tests `new_folder_made_while_the_list_is_shown_takes_the_column_back`, `ssh_late_new_folder_leaves_the_keys_where_the_user_types` (helper link cut, user types, answer late: focus stays Editor, `k`/`r` reach nothing).
- major 3 (IME composition is not counted as input): fixed — the window runner reports IME preedit/commit/drop and keys held by a composition (`WindowHandler::ime_input`); the app counts them and `keys_unmoved` is false while a composition is open. Tests `diff_answer_during_an_ime_composition_stays_in_the_background`, `window_frontend_tests.rs::ime_activity_counts_as_input`.

### New states (round 1)
- `App::composing` (set only by `ime_input`): Esc during a composition → the held key reports `ime_input(false)`; window focus loss drops the composition → `ime_input(false)`; a commit → `ime_input(false)`; quit/cancel of a diff request: no effect (the flag only blocks a late answer from taking the keys; the diff still fills in the background); a second diff request: recorded `KeysAt` replaced, newest answer id wins as before; an answer that never comes: nothing waits on it. A flag left `true` can at most keep a diff in the background (no data path), covered by the IME test's second half.
- `from: KeysAt` captured in `answer_new_at`: an error answer reopens the prompt as before (no focus move); the late answer after input leaves the keys (SSH test).

### Tests (round 1)
- `crates/vr-ide/src/changes_tests.rs`: `late_diff_answer_after_the_cursor_moved_leaves_the_list_its_keys`, `new_folder_made_while_the_list_is_shown_takes_the_column_back` (replaces round 0's `new_folder_made_while_the_list_is_shown_gives_the_list_the_keys`, which asserted the withdrawn decision), `ssh_late_new_folder_leaves_the_keys_where_the_user_types`, `diff_answer_during_an_ime_composition_stays_in_the_background`
- `crates/vr-ide/src/window_frontend_tests.rs`: `ime_activity_counts_as_input`

### Commands run + result (round 1)
- `rustfmt --edition 2024` on the 8 changed .rs files, then `--check` → `fmt=0`
- `run-heavy.sh cargo test -p vr-ide -- changes explorer window_frontend remote_git focus snapshot` → `test result: ok. 428 passed; 0 failed` (lib) + `4 passed` (integration), `1 passed`; the 5 new tests `... ok` (`qa-artifacts/FX2/related2.log`)
- `run-heavy.sh cargo test -p vr-window` → `test result: ok. 109 passed; 0 failed`
- after the `take_side_column` split and fmt: `run-heavy.sh cargo test -p vr-ide -- changes explorer focus` → `test result: ok. 327 passed; 0 failed` + `4 passed` (`qa-artifacts/FX2/final2.log`)
- `run-heavy.sh cargo clippy -p vr-ide -p vr-window --all-targets -- -D warnings` on the task tree: `error: this if statement can be collapsed` at `crates/vr-window/src/font.rs:439`. That lint is in base 8ef70432 and fixed on master by bef77727, which also fixed lints in `app_tests.rs`, `commands/terminal.rs`, `theme.rs` and `ui/mod.rs`; none of these are FX2 files. Rerun with bef77727's versions of those 5 files laid over the tree (copies in `qa-artifacts/FX2/clippy-orig/`, restored with `cp`, `cmp` identical): `Finished dev profile … in 37.13s`, `CLIPPY=0` (`qa-artifacts/FX2/clippy5.log`). The FX2 code is clippy-clean as it will be after the merge.

Round-1 rows are updated in the `## Rule compliance` table above (rows marked "round 1").

### Files
crates/vr-ide/src/app.rs
crates/vr-ide/src/changes.rs
crates/vr-ide/src/changes_tests.rs
crates/vr-ide/src/commands/explorer.rs
crates/vr-ide/src/remote_git_tests.rs
crates/vr-ide/src/window_frontend.rs
crates/vr-ide/src/window_frontend_tests.rs
crates/vr-window/src/app.rs

BLOCKED FX2: code and tests complete and green; USER-20 row fails the rule check. Reading A (brief): USER-20 = "tests prove behaviour, no loosened oracle" → pass (no oracle loosened). Reading B (user-rules.md text): batch mode, one cargo check per task, no other cargo command → the brief-ordered test and clippy runs break it. Proposed: leader confirms reading A or records the exception, then marks the row and commits ## Files.

## Fix round 2
Base 2187f6d6 (team/fx2). Findings R1-1, R1-2, R1-3 from review_FX2.md `## Re-check R1`. USER-20 (amended): one queued `cargo check --workspace --all-targets`, no other cargo command; red/green proven by reading, tests run at the batch gate.

### Failure cases (round 2)
- late SSH new-folder answer while the palette, opened from the list, is open; then Esc: test changes_tests.rs::ssh_late_new_folder_moves_the_saved_list_focus_to_the_explorer (first half)
- late SSH new-folder answer while the list has the keys and its cursor moved: same test, second half
- keys sent to a hidden list by any other route (focus left on Changes): test changes_tests.rs::keys_never_reach_a_hidden_changes_list
- late diff answer for a.txt lands in the diff tab of another file after the keys moved into that tab (list Esc), local: test changes_tests.rs::diff_swapped_under_the_keys_names_the_file_first; `r` half in the same test
- the same on an SSH place: test changes_tests.rs::ssh_diff_swapped_under_the_keys_names_the_file_first
- a diff the user asked and waited for replaces another file's diff: no notice, `k` keeps at once — existing keep_closes_the_diff_tab_of_the_kept_file (open_diff_of waits; second half opens b over a's closed tab) and revert_from_the_diff_tab_gives_the_keys_back_to_the_list (unchanged, must stay green)
- IME events that count as input (preedit, commit, cleared preedit, disabled, key held by a composition, Esc in a composition, focus loss with a composition) and those that do not (enabled, a key with no composition, focus loss with none): test vr-window input/ime/tests.rs::typing_through_the_input_method_is_reported_once
- app to background / sign-out / double submit / growing queues: n-a (no new queue; one bool per diff tab, one Option<bool> per window)
- server/API, files and shared data: n-a (no write path changed; Keep/Revert bodies unchanged)

### Progress (round 2)
- notes started before the first edit
- R1-1 code (explorer.rs take_side_column/created, app.rs route_key guard), R1-2 code (changes.rs swap mark + i18n), R1-3 code (ime.rs take_activity, runner forward) written; 6 tests added; rustfmt on the 7 changed .rs files; one queued cargo check started

### What changed (round 2)
- `crates/vr-ide/src/commands/explorer.rs` `take_side_column()`: when it hides the list, focus `Changes` → `Explorer`, and the open palette's `prev_focus` `Changes` → `Explorer` (Esc then gives the keys to the part drawn in the list's place). `created()`: reads `keys_unmoved(from)` before the column changes and keeps only that check; the `|| focus == Changes` clause is gone (take_side_column moves those keys now).
- `crates/vr-ide/src/app.rs` `route_key`: keys go to `changes::handle_key` only while `changes.shown` (a list that is not drawn never takes `k`/`r`; the key falls to the global keymap, where plain `k`/`r` are unbound).
- `crates/vr-ide/src/changes.rs`: `DiffShown.swapped` — set by `show_diff` when the diff tab already existed with another file's diff (or an unacknowledged swap) and the answer did not come forward on keys unmoved since the request (`take && keys_unmoved(diff_from)`); cleared when the user asked and waited. `handle_diff_key`: the first `k`/`r` in the diff tab while `swapped` calls `name_swapped_file` (info "The diff now shows <file>; press the key again to act on it", clears the mark, acts on nothing); the next `k`/`r` acts on the file shown.
- `crates/vr-ide/src/i18n/en.toml`, `vi.toml`: `[changes] swapped` (the notice of R1-2; outside the brief's file list because the finding asks for a notice and every user text goes through the catalog; `{path}` in both, no combining marks).
- `crates/vr-window/src/input/ime.rs`: the decision "which window events are typing through the input method, and is a composition open after it" moved here: `ImeInput::take_activity()` (once per event; set by every `Ime` event but `Enabled`, by a key a composition holds — Esc included — and by `focus_lost` when it dropped a composition). `ime_at` body moved to private `apply`, unchanged.
- `crates/vr-window/src/app.rs` runner: the three `ime_input` calls and the `held` local removed; after the event match, `if let Some(composing) = live.ime.take_activity() { self.handler.ime_input(composing) }` — one forward for every event. `Ime` import dropped (no longer used).
- palette.rs not changed: `Palette::prev_focus` is already `pub`, so the retarget lives in `take_side_column`.

### Per finding (round 2)
- R1-1 [major] (late new-folder answer under the palette leaves its saved focus on the hidden list): fixed — `take_side_column` moves focus and the palette's `prev_focus` off the list; `route_key` never hands keys to a list that is not shown. Tests `ssh_late_new_folder_moves_the_saved_list_focus_to_the_explorer` (SSH, link cut, list → palette, heal, Esc → Explorer, stray `k`/`r` act on nothing; second half: list focused and cursor moved when the answer lands → Explorer), `keys_never_reach_a_hidden_changes_list` (focus left on a hidden list: `k`/`r` keep and revert nothing). New state "list hidden while a saved focus points at it" is listed below.
- R1-2 [major, predates FX2] (late answer swaps another file into the diff tab under the keys): fixed — the swap mark; the first `k`/`r` names the file now shown and acts on nothing; the next acts on it. Rule choice: the mark holds until the first `k`/`r` in the diff tab, not only for the first input as the reviewer suggested, so a Down or a scroll typed blind before `k` is still guarded; cost: one extra key press once per unseen swap, with the notice saying why. Tests `diff_swapped_under_the_keys_names_the_file_first` (local, `k` then `r`), `ssh_diff_swapped_under_the_keys_names_the_file_first` (SSH), `a_diff_asked_and_waited_for_acts_at_once` (no notice when the user asked and waited: `k` keeps at once).
- R1-3 [minor] (runner IME wiring untested): fixed — the decision is in `ImeInput` and tested in `input/ime/tests.rs::typing_through_the_input_method_is_reported_once` (preedit, held key, its release, cleared preedit, commit, Esc in a composition, focus loss with and without one, Disabled, Enabled, a plain key). The runner only forwards `take_activity()` once per event; `window_frontend_tests::ime_activity_counts_as_input` covers the app side.

### New states (round 2)
- `DiffShown.swapped` (one bool on the shown diff): quit — not saved, gone with the tab; Esc/cancel — Esc in the diff tab does not touch it; the tab closed by the user — the next diff opens a new tab, mark false; Keep/Revert of the shown file from the list — `close_diff_of` drops the diff and the mark; an error answer (`Failed`/`NotConnected`/`Binary`) — same rule as a diff (it is the tab's content); a second request — the newest answer decides again (waited → false; another file unwaited → true; same file → mark kept); a refresh of the same file — mark kept; an answer that never comes — nothing changes, no mark; concurrent writer — n-a (UI-thread state only). Worst case of a stale `true`: one `k`/`r` shows the notice instead of acting (no data path). Tests: the three R1-2 tests.
- "list hidden while a saved focus points at it" (R1-1): `take_side_column` is the only code that hides the list while something else may hold a saved focus (the palette closes itself before any command runs, `explorer.toggle`/`changes.review` set focus themselves); every other route is caught by the `route_key` guard. The palette's `prev_focus` also picks the active place (`places.rs active_place`): after the retarget it is the explorer cursor's place, the part now drawn. Tests: the two R1-1 tests.
- `ImeInput.activity` (Option<bool>, taken once per window event): quit — dropped with the window; Esc in a composition → `Some(false)`; focus loss with a composition → `Some(false)`, without → nothing; `Disabled` → `Some(false)`; several events between two steps → each forwarded at its own event (the runner takes it after every `window_event`); a hung IME — nothing is reported, the app's `composing` keeps its last value (round-1 rule: a flag left `true` only keeps a late diff in the background). Test: `typing_through_the_input_method_is_reported_once`.

### Tests for the gate (round 2)
- `crates/vr-ide/src/changes_tests.rs::ssh_late_new_folder_moves_the_saved_list_focus_to_the_explorer` — R1-1 route (palette restore) and list-focused route, SSH
- `crates/vr-ide/src/changes_tests.rs::keys_never_reach_a_hidden_changes_list` — R1-1 guard, any route
- `crates/vr-ide/src/changes_tests.rs::diff_swapped_under_the_keys_names_the_file_first` — R1-2 local, `k` and `r`
- `crates/vr-ide/src/changes_tests.rs::ssh_diff_swapped_under_the_keys_names_the_file_first` — R1-2 SSH
- `crates/vr-ide/src/changes_tests.rs::a_diff_asked_and_waited_for_acts_at_once` — R1-2 does not block the normal flow
- `crates/vr-window/src/input/ime/tests.rs::typing_through_the_input_method_is_reported_once` — R1-3
- unchanged tests that must stay green with the new rules: every `open_diff_of` user (waited → no mark), `late_diff_answer_leaves_the_terminal_its_keys` (background swap marks b, no `k` in the tab after), `diff_asked_with_no_input_since_comes_forward`, `new_folder_made_while_the_list_is_shown_takes_the_column_back`, `ssh_late_new_folder_leaves_the_keys_where_the_user_types`, all `input/ime/tests.rs` tests (return values unchanged), `window_frontend_tests::ime_activity_counts_as_input`, `i18n_tests` (`every_key_a_call_site_names_has_an_english_entry`, `every_english_entry_is_used`, `translations_hold_only_english_keys_and_the_same_placeholders`, `catalog_text_has_no_combining_marks`)

### Red proof (round 2, by reading; USER-20 forbids running tests per task)
Against base 2187f6d6:
- `ssh_late_new_folder_moves_the_saved_list_focus_to_the_explorer`: base `take_side_column` leaves `prev_focus = Changes`; Esc → `palette::close` sets `focus = Changes` → `assert_eq!(app.focus, Focus::Explorer)` fails (left: Changes). Past it, base `route_key` hands `k` to `changes::handle_key` → `keep` of the hidden cursor row → `kept_count == 0` fails.
- `keys_never_reach_a_hidden_changes_list`: base `route_key` has no `shown` check → `k` keeps a.txt → `assert_eq!(app.changes.kept_count(), 0)` fails (left: 1).
- `diff_swapped_under_the_keys_names_the_file_first` / `ssh_…`: base `handle_diff_key` has no swap arm → the first `k` keeps a.txt → `kept_count == 0` fails (left: 1).
- `typing_through_the_input_method_is_reported_once`: base `ImeInput` has no `take_activity` → the test does not compile (E0599). The decision it checks was in the runner, out of reach of any test (the finding).
- `a_diff_asked_and_waited_for_acts_at_once`: green on base and after by design (guards the normal flow against the new mark).
Green by reading: each test traced through the new code above (`waited`/`swapped` values per step in the notes' What changed); compile proven by the cargo check below.

### Commands run + result (round 2)
- `rustfmt --edition 2024` on the 7 changed .rs files (app.rs, changes.rs, changes_tests.rs, commands/explorer.rs, vr-window app.rs, input/ime.rs, input/ime/tests.rs), then `--check` → `check=0`; `git status --short` lists only the round's 9 files
- `( cd .worktrees/fx2 && $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets )` with `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FX2/target` (background, read once): `Finished dev profile [unoptimized + debuginfo] target(s) in 51.99s`, no warning, `CHECK=0` (`qa-artifacts/FX2/check2.log`)
- no other cargo command (USER-20 amended): tests and clippy wait for the batch gate

### Self-review (round 2)
- Every place that hides the list: `review` (sets focus itself), `explorer.toggle` (sets focus itself; the palette closes before any command runs), `take_side_column` (now moves focus and the palette's saved focus). The route_key `shown` check catches any route missed.
- The swap mark changes nothing for a diff the user asked and waited for (`waited`), so every existing `open_diff_of` → `k`/`r` test keeps its behaviour; `a_diff_asked_and_waited_for_acts_at_once` pins it.
- The mark is set for a background swap too (diff tab visible or not, keys elsewhere): the same "k meant for the file shown before" risk exists once the keys move into the tab. Cost: one notice, once.
- The palette commands "Changes: Keep/Revert" are not guarded by the mark: they are chosen by name from a list, not a stray letter; plain `k`/`r` are the only keys the finding names.
- IME: `ime_at` return values are unchanged (body moved to `apply`), so the 40 existing ime tests keep their oracle; the runner calls the handler once per window event, after the match, for every arm.
- Out of scope noticed: none.

### Files (round 2)
crates/vr-ide/src/app.rs
crates/vr-ide/src/changes.rs
crates/vr-ide/src/changes_tests.rs
crates/vr-ide/src/commands/explorer.rs
crates/vr-ide/src/i18n/en.toml
crates/vr-ide/src/i18n/vi.toml
crates/vr-window/src/app.rs
crates/vr-window/src/input/ime.rs
crates/vr-window/src/input/ime/tests.rs

Files of the whole task (rounds 0–2, for the commit): the round-0 `## Files`, the round-1 `### Files`, plus the i18n toml files and `crates/vr-window/src/input/ime.rs`, `crates/vr-window/src/input/ime/tests.rs` above.

DONE FX2

## Fix round 3 (escalation)
Base 1e234bf7 (team/fx2). Finding R2-1 of review_FX2.md `## Re-check R2`, plus the root cause behind rounds 0–2.

**State: DONE.** The first escalation developer wrote the analysis and the design below and handed over at the context limit (COST-16) with no file edited. The second one applied the three design items as written (`changes.rs`, `app.rs`), wrote the tests (`changes_tests.rs`), ran rustfmt on the three files and the round's one `cargo check` (exit 0, no warning, `qa-artifacts/FX2/check3.log`). Tests run at the batch gate (USER-20, COST-38); red and green are proven by reading below. Nothing is running.

Progress (round 3): notes read → code read (`changes.rs`, `app.rs` input handlers, `App::notify`, `terminal::full_keeps_focus`, `close_doc`, `palette::open/close`) → design items 1–3 applied → tests written → rustfmt → cargo check → notes.

### Root cause
Keep and Revert take their file from `changes::target()`, which reads live state when the action runs: `diff_active()` (focus is Editor and the active view is the diff tab) → the diff's file, else `changes.selected()` → the list's cursor row. Nothing in `target()` asks two things: **is that file drawn under the keys**, and **did the user bring the keys there (or wait for the answer)**. Rounds 0–2 asked those questions on the way in, one route each (`may_take_keys` on the diff answer, the `shown` check in `route_key`, the swap arm in `handle_diff_key`), so every route that does not pass such a check reaches the action unguarded. `diff_active()` is also wrong by itself: it is true while an editor-strip terminal (`App::editor_term`) is drawn over the diff tab and has the keys.

Fix layer: `target()` is the only function that picks the file and `keep()` / `revert()` the only ones that act on it; all checks go there, plus one corrected predicate (`diff_active`) and one mark set where an unasked arrival of the keys can be seen (before each key/click, on each tick).

### Callers walked (every way into Keep / Revert)
`target()` is called only by `keep()` and `revert()` (changes.rs). Their callers:

| Route | Code | State when it runs | Covered by (after the fix) |
|---|---|---|---|
| `k` / `r` in the list | `changes::handle_key` ← `route_key` only while `focus == Changes && changes.shown` (app.rs:1567) | list drawn, keys in it | `target()` list branch (`list_drawn`) |
| `k` / `r` in the diff tab | `changes::handle_diff_key` ← `route_key` while `focus == Editor`; needs `diff_active` | diff tab drawn with the keys | `target()` diff branch: `swapped` → notice, nothing done. The arm in `handle_diff_key` is dropped |
| palette "Changes: Keep/Revert" (Enter or click on the row) | `palette::accept` → `close` (focus = `prev_focus`) → `run_command` → commands/changes.rs:41,46 | whatever had the keys before the palette | `target()` (was unguarded: R2-1) |
| keymap chord, any focus | `route_key` tail (app.rs:1606) → `palette::close` → `run_command` | focus Editor / Explorer / Changes (also when the list is hidden) / FindBar / Search / Palette | `target()` |
| `[terminal]` keymap chord | `terminal::handle_key` (terminal.rs:2439, 2449), `legacy_toggle` (2575) → `run_command` | panel terminal, editor-strip terminal, full-screen terminal has the keys | `target()`: diff branch is off while a strip terminal covers the diff (`diff_active` fix), list branch is off under a full-screen terminal (`list_drawn`) |
| find box chord | `search::handle_key` → only `BOX_COMMANDS` | — | n-a: no `changes.*` in that list |
| explorer right-click menu | `explorer_menu::choose` → `MenuAction::Command` | — | n-a: no menu item names `changes.*` (`grep changes explorer_menu.rs` empty) |
| slash commands | `slash.rs` own table | — | n-a: no changes command |
| mouse | `changes::handle_mouse`: wheel, click selects a row and opens its diff | — | n-a: no mouse target for Keep/Revert (D-UX4-12) |
| Revert confirm | `DialogAction::ChangesRevert(change)` → `answer_revert` | the change named in the dialog | bound when asked; the thread re-checks the status (`Refusal::ListChanged`) |
| `changes.open` (Enter, click, palette, chord) | `open()` → `open_diff` | list cursor row | not Keep/Revert; the diff names its file in the header and comes forward only on unmoved keys; anything else is marked `swapped` or filled in the background |

### Open routes found by the walk (all verified by reading 1e234bf7)
- **H0 = R2-1**: a command (palette, chord) on a `swapped` diff keeps the swapped file; only plain `k`/`r` look at the mark.
- **H1**: `target()` falls back to `changes.selected()` when the list is **hidden**. Palette "Changes: Keep" from a file tab with the list hidden keeps the hidden (possibly stale: `tick` stops refreshing a hidden list) cursor row silently.
- **H2**: the same fallback under a **full-screen terminal** (`terminal::full_screen`): `changes.shown` is true but `ui::draw_layers` returns before drawing the side column; a `[terminal]` chord bound to `changes.keep` acts on the covered row.
- **H3**: `diff_active()` ignores `App::editor_term`. With the diff tab the active document and an editor-strip terminal drawn over it with the keys (`show_editor_tab`: focus Editor, `active` unchanged): (a) `may_take_keys` is true → a late diff answer calls `set_active`, which drops `editor_term` → the diff takes the editor area and the keys from the terminal the user types in (FX2's original major, strip-terminal variant); (b) `target()` returns the covered diff's file for commands; (c) `close_diff_of` (`had_keys = diff_active`) moves the keys from the terminal to the list when a Keep/Revert answer closes the diff tab.
- **H4**: the diff tab gets the keys with no input and no diff answer: the active tab closes on an answer (`finish_revert` of a removed file changes.rs:1642, `remote/lifecycle.rs:715` end of an SSH place, `place_jobs.rs:907/926` save-then-close, `explorer.rs:4117` delete), `close_doc` leaves `active` on the neighbour = the diff tab; or the strip terminal over it closes (`terminal::close_by_id` on a connection end); or the last panel tab closes (`take_tab` → `hide` → `focus_editor`). `swapped` is false → the next `k` keeps at once.
- **H5 (not fixed, out of scope, see below)**: a list refresh that drops the cursor's file leaves the cursor on a neighbour row.

### Design (applied as written)
All in `crates/vr-ide/src/changes.rs` unless said.

1. `diff_active` = editor has the focus **and** the diff tab is drawn:
```rust
/// The diff tab is drawn in the editor area (no editor-strip terminal over it) and the editor
/// has the keys.
pub fn diff_active(app: &App) -> bool {
    app.focus == Focus::Editor && diff_drawn(app)
}

fn diff_drawn(app: &App) -> bool {
    crate::commands::terminal::shown_editor(app).is_none()
        && app.views.get(app.active).is_some_and(|v| v.title == Some(DIFF_TITLE))
}

/// A key typed now reaches the diff tab: at once, or when the open palette closes.
fn diff_gets_keys(app: &App) -> bool {
    let focus = app.palette.as_ref().map_or(app.focus, |p| p.prev_focus);
    focus == Focus::Editor && diff_drawn(app)
}
```
(`map_or(app.focus, |p| p.prev_focus)` is the expression `terminal::focus_slot`, `terminal::has_focus` and `places::active_place` already use.) Closes H3 a/b/c through the three users of `diff_active` (`may_take_keys`, `target`, `close_diff_of`).

2. One picker with every check:
```rust
/// The file Keep and Revert act on; `None` after a notice says why there is none. The one
/// place that picks it, for every way in (the list's and the diff tab's `k` and `r`, the
/// palette, a keymap chord in any part): the diff tab's file while that tab is drawn with the
/// keys, named first when it came under them unasked ([`DiffShown::swapped`]); else the cursor
/// row of the list while the list is drawn.
fn target(app: &mut App) -> Option<Change> {
    note_unasked_keys(app);
    let found = if diff_active(app) {
        if app.changes.diff.as_ref().is_some_and(|d| d.swapped) {
            name_swapped_file(app);
            return None;
        }
        app.changes.diff.as_ref().map(|d| d.change.clone())
    } else if list_drawn(app) {
        app.changes.selected().cloned()
    } else {
        None
    };
    if found.is_none() {
        app.info(app.t("changes.nothing"));
    }
    found
}

/// The list is drawn in the side column: shown, and no full-screen terminal has the window.
fn list_drawn(app: &App) -> bool {
    app.changes.shown && !crate::commands::terminal::full_screen(app)
}

pub fn keep(app: &mut App) {
    if let Some(change) = target(app) {
        keep_change(app, change);
    }
}

pub fn revert(app: &mut App) {
    if let Some(change) = target(app) {
        ask_revert(app, change);
    }
}
```
`handle_diff_key`: delete the `swapped` local and the `KeyCode::Char('k' | 'r') if swapped` arm (the reviewer's R2 fix). `name_swapped_file` stays as is (clears the mark, one notice `changes.swapped`, en + vi unchanged). No new i18n key: the hidden/covered list reuses `changes.nothing` ("No changed file selected"). Closes H0, H1, H2.

3. H4, one mark at the one place an unasked arrival shows. New field in `ChangesView` (derives `Default` → false):
```rust
    /// The diff tab had the keys when the user's last key or click was handled, or an answer
    /// they waited for brought it forward since.
    diff_had_keys: bool,
```
```rust
/// The diff tab got the keys with no key or click of the user's and no answer they waited for
/// (the tab or terminal that had them closed, the panel that had them went away): its file is
/// marked [`DiffShown::swapped`]. Runs before each key and click is handled, on every tick and
/// before Keep or Revert pick their file.
fn note_unasked_keys(app: &mut App) {
    let has = diff_gets_keys(app);
    if has
        && !app.changes.diff_had_keys
        && let Some(d) = app.changes.diff.as_mut()
    {
        d.swapped = true;
    }
    app.changes.diff_had_keys = has;
}

/// Before a key or a click is handled.
pub(crate) fn before_input(app: &mut App) {
    note_unasked_keys(app);
}

/// After a key or a click was handled: where it left the keys is the user's doing.
pub(crate) fn after_input(app: &mut App) {
    app.changes.diff_had_keys = diff_gets_keys(app);
}
```
- `tick()`: first line `note_unasked_keys(app);` (before `poll_diff`, so `show_diff`'s `d.swapped ||` carries the mark into a refill).
- `show_diff`: after `if take { app.focus = Focus::Editor; }` add `if waited { app.changes.diff_had_keys = true; }` (`waited` implies `take`).
- `crates/vr-ide/src/app.rs` `handle_key_at`: `crate::changes::before_input(self);` before `self.route_key(key, now);`, `crate::changes::after_input(self);` right after it. `handle_mouse_at`: the same pair around `self.route_mouse(ev);`. Paste and IME events move neither focus nor tabs, so they need no pair. `before_input` always runs first, so an arrival between two passes is marked before any event (a key release, a mouse move) can record it as the user's.
- `DiffShown::swapped` doc comment: "This diff came under the keys while the user was not waiting for it: it replaced another file's in the tab, or the tab got the keys when the part that had them went away. The next Keep or Revert may be meant for what was there before, so it only names this file."
- A key that finds its part gone and falls through to the diff tab inside one key event (`terminal::handle_key` "not shown" → `focus_editor` → `handle_diff_key`; `Focus::Search && !search.visible`): `before_input` recorded `false`, `target()` calls `note_unasked_keys` → marked → notice, nothing done.
- The palette does not trip it: with the palette opened from the diff tab `diff_gets_keys` stays true (`prev_focus`), so "Changes: Keep" on a diff the user saw acts at once.

Accepted behaviour kept: the mark holds until the first Keep/Revert attempt, one notice, en + vi; a diff asked and waited for acts at once; D-UX4-16 untouched (`take_side_column`, `created` not edited).

### Traces of existing tests against the design (by reading; none should change)
- `open_diff_of`: Enter in the list (`after_input` → false), `settle` → `show_diff` waited → `diff_had_keys = true` → `k`/`r` act at once (`keep_closes_the_diff_tab_of_the_kept_file`, `revert_from_the_diff_tab_…`, `a_diff_asked_and_waited_for_acts_at_once`, `binary_file_shows_binary_and_reverts` via `changes::open` + unmoved keys).
- `swap_under_the_keys_names_the_file_first` (local + SSH) and the `r` half: Esc in the list is an input → `after_input` true; answer swaps → `swapped`; first `k`/`r` → `target()` notice; second acts. Same oracle, now through `target()`.
- `late_diff_answer_*`, `diff_asked_with_no_input_since_comes_forward`, `late_diff_answer_after_the_cursor_moved_…`, IME test: keys in the panel terminal / palette / dialog / list / file tab → `diff_gets_keys` false throughout; behaviour unchanged. `fake_terminal` is a panel tab, so `shown_editor` is `None`.
- `cancel_changes_nothing`, `second_revert_while_one_runs_is_refused` call `changes::revert` with the list shown → list branch. `keys_never_reach_a_hidden_changes_list` unchanged (`route_key` guard stays).
- No test outside `changes_tests.rs` uses the diff tab (`grep DIFF_TITLE|diff_active` in other test files: none).
- No existing test gives the diff tab the keys by direct field writes and then presses `k`/`r` in it after a tick (that would now read as an unasked arrival).

### Failure cases (round 3)
- command reaches Keep through a path the key guard does not see, swapped diff, local: test changes_tests.rs::keep_command_names_a_swapped_diff_first; the R2-1 scenario as reported (the answer lands under the open palette, then "Changes: Keep" is picked): test changes_tests.rs::keep_picked_in_the_palette_names_a_diff_swapped_under_it
- the same for Revert by command; the confirm names the shown file; nothing changes without a confirm: test changes_tests.rs::revert_command_names_a_swapped_diff_first
- the same on an SSH place: tests changes_tests.rs::ssh_keep_command_names_a_swapped_diff_first, changes_tests.rs::ssh_revert_command_names_a_swapped_diff_first
- command while the list is hidden (H1) and under a full-screen terminal (H2): test changes_tests.rs::keep_and_revert_commands_need_a_drawn_file
- key routing after an async answer, editor-strip terminal over the diff tab (H3a) and a command there (H3b): test changes_tests.rs::late_diff_answer_leaves_an_editor_strip_terminal_its_keys
- revert answer closes the diff tab under a strip terminal (H3c): test changes_tests.rs::revert_answer_leaves_an_editor_strip_terminal_its_keys
- the diff tab gets the keys when the active tab closes on an answer (H4): test changes_tests.rs::diff_tab_that_gets_the_keys_unasked_names_its_file_first
- saved focus of a modal pointing at a hidden part: palette `prev_focus` → hidden list is R1-1 (tests of round 2 stay); palette over a file tab that closes → `diff_gets_keys` reads `prev_focus`, so the arrival is marked on the tick (covered by the rule; same code path as the H4 test)
- content swapped under the keys, diff tab: round-2 tests (unchanged oracle); list: see H5 below
- a diff asked and waited for, and Keep on a seen diff through the palette, still act at once: existing `a_diff_asked_and_waited_for_acts_at_once`; palette case by the trace above
- app to background / sign-out / double submit / queues: n-a (one bool on the view) · server/API, files and shared data: n-a (Keep/Revert bodies unchanged)

### Tests for the gate (round 3) — written in `crates/vr-ide/src/changes_tests.rs`
Answers are applied only in `tick` (`settle`), so each step order below is deterministic. 9 new tests (1a–1c, 2a–2b, 3–6 below), none removed; 2 existing tests call the changed helpers.

Helper changes (no assertion removed):
- `swap_under_the_keys_names_the_file_first` has a fourth parameter `keep: fn(&mut App)`, called in place of its two `press(app, KeyCode::Char('k'))`; every assertion stays. The two existing callers pass `keep_key`.
- The `r` half of `diff_swapped_under_the_keys_names_the_file_first` moved, step for step, into `swap_under_the_keys_asks_no_revert_first(app, dir, revert: fn(&mut App))`; that test calls it with `revert_key`. One assertion added there: the first Revert leaves an Info notice that names `b.txt`.
- Named fns: `keep_key`, `keep_command` (`run_command("changes.keep")`), `revert_key`, `revert_command` (`run_command("changes.revert")`). `run_command` is what `palette::accept` and the keymap tail of `route_key` call after `palette::close`.
- `commands_act_on_nothing(app)`: runs `keep_command` then `revert_command`, each after `notices.clear()`, and asserts the Info notices are exactly `["No changed file selected"]` (`App::notify` → `push_notice` has no dedupe and no cap; no tick runs between the command and the assert, so the 5 s expiry cannot drop it); then `settle`, `kept_count == 0`, `rows` unchanged, no dialog.
```rust
/// An editor-strip terminal tab (no process) drawn in the editor area with the keys, as after
/// a click on its tab.
fn strip_terminal(app: &mut App) {
    let conn = crate::ssh_conn::model::ConnId([7; 16]);
    let tab = crate::commands::terminal::TermTab::fake_editor(conn, "shell", PlaceId::LOCAL);
    app.terminal.editor.push(tab);
    let last = app.terminal.editor.len() - 1;
    crate::commands::terminal::show_editor_tab(app, last);
}
```
(`TermTab::fake_editor` is `#[cfg(test)] pub`, used the same way in `ui/tests/welcome_tests.rs:431`; `show_editor_tab`, `editor_has_keys`, `full_screen` are `pub`; `TerminalPanel::full` is `pub`.)

The planned test 1 (Keep and Revert halves in one test) is split so each route has its own red; an SSH Revert test and the R2-1 scenario as the reviewer reported it were added.

1a. `keep_command_names_a_swapped_diff_first` — `three_edited`, `review_app`; `swap_under_the_keys_names_the_file_first(&mut app, "c.txt", "a.txt", keep_command)`. Red on 1e234bf7: the first `changes.keep` keeps a.txt → `kept_count == 0` fails (left 1).
1b. `revert_command_names_a_swapped_diff_first` — `swap_under_the_keys_asks_no_revert_first(&mut app, &f.dir, revert_command)`: `open_diff_of("c.txt")`, `ask_diff("b.txt")`, `notices.clear()`, Esc, `settle`, `assert!(diff_active)`; first run → `dialog.is_none()` and an Info notice naming b.txt; second run → the dialog's `ChangesRevert(c).label() == "b.txt"`; Esc → no dialog; `b.txt` still `"edited\n"`. Red: the first `changes.revert` opens the confirm → `dialog.is_none()` fails.
1c. `keep_picked_in_the_palette_names_a_diff_swapped_under_it` (R2-1 as reported) — `open_diff_of("c.txt")`, `ask_diff("a.txt")`, `notices.clear()`, Esc (the diff of c.txt has the keys), `palette::open`, `settle` (the answer lands under the palette: focus stays `Palette`, the diff is a.txt's), then what Enter on the row does: `palette::close`, `keep_command` → `kept_count == 0`, `rows` unchanged, an Info notice naming a.txt; `keep_command` again → `kept_count == 1`, `rows == ["M b.txt", "M c.txt"]`. Red: the first `changes.keep` keeps a.txt.
2a. `ssh_keep_command_names_a_swapped_diff_first` — `ssh_review(&three_edited())`, the Keep helper with `keep_command`. Red: as 1a.
2b. `ssh_revert_command_names_a_swapped_diff_first` — `ssh_review`, the Revert helper with `revert_command`. Red: as 1b.
3. `keep_and_revert_commands_need_a_drawn_file` — `review_app(three_edited)`, `select("a.txt")`; `app.run_command("explorer.focus", …)` → `!changes.shown`; `commands_act_on_nothing`. Second half: `open_list`, `select("a.txt")`, `fake_terminal`, `app.focus = Focus::Terminal; app.terminal.full = true;` → `assert!(terminal::full_screen(&app))` (`full_editor` is `None`, so `full_keeps_focus` = `has_focus`: focus `Terminal`, panel visible, one tab), `commands_act_on_nothing`, still full screen. Red: `changes.keep` keeps the hidden row and says nothing → the notice assert fails (left `[]`).
4. `late_diff_answer_leaves_an_editor_strip_terminal_its_keys` — `review_app(three_edited)`; `open_diff_of("c.txt")`; `ask_diff("a.txt")`; `strip_terminal`; `settle`; assert `terminal::editor_has_keys(&app)` (the terminal still has the editor area), `!changes::diff_active(&app)`, diff label `"a.txt"` (filled in the background); `stray_keys_keep_and_revert_nothing`; then `select("b.txt")`, `run_command("changes.keep")`, `settle` → `rows == ["M a.txt", "M c.txt"]` (the list's row, never the covered diff's file). Red: `may_take_keys` true through `diff_active` → `set_active` drops `editor_term` → `editor_has_keys` fails.
5. `revert_answer_leaves_an_editor_strip_terminal_its_keys` — `open_diff_of("b.txt")`; `r`; `assert!(dialog.is_some())`; Left; Enter; `strip_terminal`; `settle`; b.txt reads `"head\n"`; `diff_tabs == 0`; `focus == Focus::Editor`; `editor_has_keys`; `stray_keys_keep_and_revert_nothing`. Red: `close_diff_of` sets `Focus::Changes` → the focus assert fails.
6. `diff_tab_that_gets_the_keys_unasked_names_its_file_first` — `three_edited` plus `let u = f.write("u.txt", "scratch\n")`; `review_app`; `app.open_path(&u)`, `let file_tab = app.active`; `open_diff_of("a.txt")` (diff tab is the next index); `select("u.txt")`, `app.focus = Focus::Changes`, `r`, Left, Enter (as `revert_row`, without its `settle`); back in the file: `app.set_active(file_tab); app.focus = Focus::Editor;` then `press(Right)`; `settle`; assert `!u.exists()`, no open tab holds u.txt, `changes::diff_active(&app)`, the diff is a.txt's; `k` → `kept_count == 0` and one more Info notice containing "a.txt"; `k` again → `kept_count == 1`, no row ending " a.txt". Trace: `finish_revert` → `close_doc(file_tab)` (unmodified) → `active` stays = the diff tab; `close_diff_of(u)` does nothing (the diff shows a.txt); next tick `note_unasked_keys` marks. Red: no mark on the base → the first `k` keeps a.txt.

### Red proof (round 3, by reading; USER-20 forbids running tests per task)
Each against 1e234bf7, where `keep()` / `revert()` call `target()` = the diff's file while `focus == Editor` and the active view is the diff tab (no look at `swapped`, at `editor_term`, at `shown`), else `changes.selected()`:
- 1a, 2a: `run_command("changes.keep")` → `keep()` → `target()` = a.txt → kept on the first run → `assert_eq!(kept_count, 0)` fails (left 1).
- 1b, 2b: `run_command("changes.revert")` → `target()` = b.txt → `ask_revert` opens the confirm on the first run → `assert!(app.dialog.is_none())` fails.
- 1c: after `palette::close` the focus is `Editor` on the diff tab → `target()` = a.txt → kept → `kept_count == 0` fails.
- 3: list hidden → `target()` = `changes.selected()` = a.txt → kept, no notice → `texts == ["No changed file selected"]` fails (left `[]`). The second half alone fails the same way (the same fallback under the full-screen terminal).
- 4: `diff_active` is true under the strip terminal → `may_take_keys` → `set_active` takes `editor_term` → `editor_has_keys` fails.
- 5: `close_diff_of`: `had_keys = diff_active` is true → `focus = Changes` → `assert_eq!(focus, Editor)` fails.
- 6: no mark → the first `k` → `handle_diff_key` → `keep()` keeps a.txt → `kept_count == 0` fails.

Green by reading (final code):
- 1a/2a/1b/2b: Esc in the list is an input, `after_input` records the diff tab's keys; the answer swaps the file with `take && !waited` → `swapped`; the first command → `target()`: `note_unasked_keys` no-op, `diff_active`, `swapped` → `name_swapped_file` (one notice, mark cleared), `None`; the second → the file shown.
- 1c: with the palette open `diff_gets_keys` reads `prev_focus` (Editor) → no unasked mark; `show_diff` under the modal: `take` false, other file → `swapped`; after `palette::close` the path is as 1a.
- 3: `diff_active` false (focus Explorer / Terminal); `list_drawn` false (`!shown`; `full_screen`) → `None` + `changes.nothing`.
- 4: `diff_drawn` false (`shown_editor` is `Some`) → `may_take_keys` false (keys moved: focus Changes → Editor) → filled in the background, `editor_term` kept; `k`/`r` go to `terminal::handle_key` (slot `Editor`); `changes.keep` → list branch → b.txt.
- 5: `had_keys` false → the focus stays `Editor`; `close_doc` leaves `editor_term` alone.
- 6: `finish_revert` → `find_tab(u.txt)` (fixture paths are canonical; the tab is unmodified after `Right`) → `close_doc(file_tab)` → `active` stays on the index, now the diff tab; next tick or the `k`'s `before_input`: `has && !diff_had_keys` → `swapped`; first `k` names a.txt, second keeps it.
- Existing tests: the traces under "Traces of existing tests against the design" hold for the code as applied (re-read: `open_diff_of` → waited → `diff_had_keys = true`; list Esc → `after_input`).

### New states (round 3)
- `ChangesView::diff_had_keys` (one bool, UI thread only): quit — not saved; Esc / cancel — an input, recorded by `after_input`; an error answer in the diff tab — same rule (it is the tab's content); a second request — `show_diff` decides again, the mark carries through `d.swapped ||`; the input changing — every key and click re-records it; a call that never returns — nothing waits on it; concurrent writer — n-a. A stale `true` cannot outlive the next key, click or tick (each recomputes it). A wrong `false` costs one notice and one extra key (safe side); it cannot keep or revert anything.
- `target()` returning `None` for a list that is not drawn: the commands say "No changed file selected" and do nothing.

### Per finding (round 3)
- R2-1 [major]: fixed — the guard is in `target()`, the one picker of `keep()` and `revert()`; the arm in `handle_diff_key` is dropped, so every way in (diff `k`/`r`, list `k`/`r`, palette, keymap chord in any part, `[terminal]` chord) passes the same check. Tests 1a, 1b, 1c, 2a, 2b.
- H1, H2 (hidden list, list under a full-screen terminal): fixed — `list_drawn` in `target()`. Test 3.
- H3 a/b/c (editor-strip terminal over the diff tab): fixed — `diff_active` asks `diff_drawn`. Tests 4, 5.
- H4 (the diff tab gets the keys unasked): fixed — `note_unasked_keys` / `diff_had_keys`. Test 6.
- H5: not changed (out of scope by the brief; a product decision for the user).
- Round 0, R1 and R2 findings stay closed: their code is unchanged except the `handle_diff_key` arm, whose check now runs in `target()`; their tests are unchanged in what they assert (`swap_under_the_keys_names_the_file_first` only takes the Keep action as a parameter).

### Out-of-scope issues noticed
- H5: `ChangesView::rebuild` keeps the cursor on the same file, but when that file leaves the list on a refresh (another process reverts or commits it) the cursor stays on the index, now another file; a `k` typed then keeps that one. The list is live by D-UX4-8 ("the list refreshes on file and .git events"), the row is drawn where the keys are, and no keys move. A mark here would put a notice after every own Revert from the list (the reverted row leaves on the refresh) unless own reverts are tracked: a product choice, not taken in this round. Proposed: its own board row.
- `changes.open` with the list hidden opens the diff of the hidden cursor row (not Keep/Revert; the diff names its file). Left as is.
- A window under 3 rows draws no part at all (`layout::compute`): every key acts unseen there, not specific to Keep/Revert. The same class: a side column that takes the whole width leaves the editor area no cells while the editor has the keys (`terminal::covered` describes that frame); `diff_drawn` does not read the layout, so a `k` there acts on a diff tab with no cells. It applies to every editor key. Proposed: one board row for "keys never go to a part with no cells".
- With a strip terminal over the diff tab and the list drawn, `changes.keep` by command acts on the list's cursor row (drawn). Kept as designed.

### What changed (round 3)
- `crates/vr-ide/src/changes.rs`: `target()` takes `&mut App`, is the one picker and says why it has no file (`changes.swapped` through `name_swapped_file`, else `changes.nothing`); `keep()` / `revert()` only act on what it returns. New `list_drawn`, `diff_drawn`, `diff_gets_keys`, `note_unasked_keys`, `before_input`, `after_input`; `diff_active` = editor focus and `diff_drawn`. `ChangesView::diff_had_keys`. `tick` calls `note_unasked_keys` first; `show_diff` sets `diff_had_keys` on a waited answer. `handle_diff_key` lost its `swapped` local and arm. Doc comments of `DiffShown::swapped` and `name_swapped_file` say what the mark means now.
- `crates/vr-ide/src/app.rs`: `handle_key_at` and `handle_mouse_at` call `changes::before_input` / `after_input` around `route_key` / `route_mouse`.
- `crates/vr-ide/src/changes_tests.rs`: the helpers and tests listed under "Tests for the gate (round 3)".
- No i18n key, command, keymap entry or setting added or changed.

### Commands run + result (round 3)
- `rustfmt --edition 2024 crates/vr-ide/src/changes.rs crates/vr-ide/src/changes_tests.rs crates/vr-ide/src/app.rs`, then `--check` on the same three → clean (`FMT_OK`). `git status --short` in the worktree: only those three files.
- The one cargo command (USER-20), background task, log read once (`qa-artifacts/FX2/check3.log`):
```
$ ( cd .worktrees/fx2 && $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets )
    Checking vr-ide v0.3.0 (/home/vu-dev/DEV/vr-ide/.worktrees/fx2/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 2.56s
exit=0
```
No warning, no error. No test, clippy or build ran (USER-20); the tests above run at the batch gate.
- `$TEAM_BIN/rule-checks.sh notes-table` on these notes → `ok`.

### Self-review (round 3)
- Every caller of `target()` is `keep()` or `revert()`; `grep -rn "changes::keep\|changes::revert\|handle_diff_key\|diff_active" crates` finds only `commands/changes.rs` (the two commands), `app.rs` (`handle_diff_key` in `route_key`), `changes.rs` and the tests. No other code picks a Keep/Revert file.
- `diff_active` has three users (`may_take_keys`, `target`, `close_diff_of`) plus `handle_diff_key`; all four want "drawn with the keys".
- Wrong `true` in `diff_had_keys` (the unsafe side) needs a key or click that itself brings the keys to the diff tab without the user seeing it. One such path exists in code: a key typed while the focus names a part that is not shown falls through to the editor (`terminal::handle_key` "not shown", `Focus::Search && !search.visible`). A `k`/`r` as that key is marked by `target()` (`note_unasked_keys` runs there before the file is picked). Another key first would be recorded as the user's by `after_input`; no test covers it. That state is not reachable by a known route: every code that hides those parts moves the focus when it hides (`terminal::hide` → `focus_editor`, `find::close_box`), so the arrival happens outside a key and the tick marks it; `terminal::covered` is the no-cells frame listed above.
- Process: the six tests at the end of `changes_tests.rs` were appended with one shell heredoc (`cat >>`) instead of the Edit tool; later changes to that file used Edit and rustfmt. No other scripted write.
- The three `.r3base` copies made before editing equal `git show 1e234bf7:<file>` (`cmp`); no mutation or debug line was made, so nothing was restored. They were removed from `qa-artifacts/FX2/`.

### Files (round 3)
- crates/vr-ide/src/changes.rs
- crates/vr-ide/src/app.rs
- crates/vr-ide/src/changes_tests.rs

DONE FX2
