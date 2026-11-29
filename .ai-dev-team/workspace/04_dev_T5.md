# T5 In-IDE folder picker popup (+ wire welcome Add workspace)
- Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-a18713423da9c9482 (branch worktree-agent-a18713423da9c9482)
- Skills called: ai-dev-team:implementation, ai-dev-team:ui-ux-design (TUI rules only)
- Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, SubagentHandback (+ deferred TaskStop etc.)

## Progress
- read: spec AC-2/AC-8, decisions D3/D5, capabilities.md, ui/dialog.rs, ui/palette.rs, ai picker render (ui/ai_view.rs), slash::DirListing, app_workspace JOB_WAIT pattern
- red: wrote the state and render tests together with the code. The first run had 6 real failures (initial highlight on `..`, `~user` taken as a path, hidden toggle losing the highlight, PageUp before the first frame, a test deadlock in an edition-2024 if-let, missing snapshots). All fixed in code, not in tests.
- red-proof (BASE-51): `go_to` mutated to a blocking `recv()` → `folder_picker_slow_folder_does_not_block_the_ui` hung (killed by `timeout 100`, exit 143). File restored from `qa-artifacts/T5/folder_picker.rs.orig`, `cmp` = identical.
- code: done. Snapshots accepted once, after the code was final (15 files).
- related tests, clippy (default + --no-default-features), guard: green (output below)
- PHASE-A DONE. Phase B (wiring welcome Add workspace) waits for "T1 committed".

## Files (phase A)
- new `crates/vr-ide/src/folder_picker.rs`: picker state + 11 tests
- new `crates/vr-ide/src/ui/folder_picker.rs`: render + 9 tests (5 snapshot sets × 80x24 / 120x40 / 40x12)
- new `crates/vr-ide/src/ui/snapshots/vr_ide__ui__folder_picker__tests__folder_picker_{listing,filtered,unreadable,scrolled,typed_path}_{80x24,120x40,40x12}.snap`
- `crates/vr-ide/src/lib.rs` (+`pub mod folder_picker;`), `crates/vr-ide/src/ui/mod.rs` (+`pub mod folder_picker;`)
- `$TEAM_STATE/capabilities.md` (+1 line)

## API for callers (welcome = phase B; AI picker "+ Add folder…" = T2)
```rust
use crate::folder_picker::{FolderPicker, PickOutcome, start_dir};
let home = crate::session::home_dir().unwrap_or_else(|| "/".into());
let start = start_dir(&home, active_root_path);          // Option<&Path>: parent of the active root, else home
let private = vec![crate::ai::accounts::accounts_dir(&state)];   // SEC-16: never listed
let mut picker = FolderPicker::new(&start, &home, private).titled("Add Folder");
// keys / paste / mouse, routed first while open (modal):
match picker.handle_key(&key) /* handle_paste(&text) -> (); handle_mouse(&ev) -> PickOutcome */ {
    PickOutcome::Pending => {}
    PickOutcome::Picked(dir) => { /* close, then apply caller rules: /ws open (welcome) or /ws add (AI) */ }
    PickOutcome::Cancelled => { /* close */ }
}
// draw (overlay, after the palette): crate::ui::folder_picker::render(frame, area, &mut picker, theme)
// event loop background pass: if picker.poll() { app.dirty = true }   // a slow folder answered
```
- The picker does NOT validate `Picked(path)` (exists / UTF-8 / nested root). The caller's `/ws open` / `/ws add` code reports refusals as it does today.
- Phase B plan: `App.folder_picker: Option<(FolderPicker, PickFor)>` with `enum PickFor { OpenWorkspace }`. T2 adds `PickFor::AiAddFolder { tool, account, … }` and its match arm. Key/mouse/paste routing, render and `poll` are shared, so T2 only adds the variant and its arm.

## Keys (popup only, listed in its footer; USER-5: ctrl / plain keys, no alt, no ctrl+shift)
| Key | Action |
|---|---|
| Up / Down / PageUp / PageDown | move the highlight (wheel: 3 rows) |
| Enter | go into the highlighted folder; the `..` row goes up; with a typed path: go there (auto-repeat ignored) |
| Backspace (empty input) | go up, highlighting the folder just left |
| typing | filter (case-insensitive substring). A leading `.` also shows hidden folders. Text with `/`, or `~` alone, is a path (`~` and `~/x` expanded; relative paths are under the folder shown) |
| paste | into the input (a path) |
| ctrl+o / [Open this folder] | pick the folder shown (or the typed path) |
| ctrl+t / [ ] hidden | show / hide hidden folders |
| Esc / [Cancel] | cancel |
| click / double click (400 ms) | select / go in |

## Design (USER-3: built directly, design QA reviews the render)
A palette-like popup under the tab bar, at most 72 cells wide, with a stable height (list up to 12 rows); the status row stays visible. From top to bottom:
- path row: bold info colour, shortened from the left, with `i/n` when the list overflows
- input: `> ` with a dim placeholder "filter or path (~/…)" and the hidden toggle on the right
- list: `▸ name/` in the explorer's Folder colour, `..` dim, highlight in `list_selected`, notices dim or in the error colour, and an "enter: go to …/path" note
- buttons: `[Open this folder]` (button_selected) and `[Cancel]`
- key footer: keys in the warning colour, words dim. It wraps to 2 rows at 40 columns, and key rows give way when the list would get fewer than 3 rows.

Snapshots are listed above (default synthwave theme). `folder_picker_render_is_themed` checks the popup, highlight and button colours in dark, light, dracula and synthwave.

## Commands + output (trimmed)
```
$ cargo test -p vr-ide folder_picker
test folder_picker::tests::folder_picker_starts_in_home_or_the_parent_of_the_active_root ... ok
test folder_picker::tests::folder_picker_lists_sorted_sub_folders_hidden_behind_a_toggle ... ok
test folder_picker::tests::folder_picker_enter_goes_in_and_backspace_or_dotdot_goes_up ... ok
test folder_picker::tests::folder_picker_typing_filters_and_enter_takes_the_top_match ... ok
test folder_picker::tests::folder_picker_typed_or_pasted_path_with_tilde ... ok
test folder_picker::tests::folder_picker_ctrl_o_picks_the_folder_shown_and_esc_cancels ... ok
test folder_picker::tests::folder_picker_unreadable_or_missing_folder_shows_a_notice_row ... ok
test folder_picker::tests::folder_picker_lists_links_to_folders_and_hides_private_folders ... ok
test folder_picker::tests::folder_picker_huge_folder_is_capped_with_a_notice ... ok
test folder_picker::tests::folder_picker_slow_folder_does_not_block_the_ui ... ok
test folder_picker::tests::folder_picker_mouse_click_double_click_and_wheel ... ok
test ui::folder_picker::tests::folder_picker_render_listing ... ok
test ui::folder_picker::tests::folder_picker_render_filter_and_error_rows ... ok
test ui::folder_picker::tests::folder_picker_render_long_list_scrolls_and_counts ... ok
test ui::folder_picker::tests::folder_picker_long_path_is_shortened_from_the_left ... ok
test ui::folder_picker::tests::folder_picker_render_is_themed ... ok
test ui::folder_picker::tests::folder_picker_mouse_hits_what_was_drawn ... ok
test ui::folder_picker::tests::folder_picker_tiny_screen_draws_nothing ... ok
test ui::folder_picker::tests::folder_picker_render_typed_path ... ok
test ui::folder_picker::tests::folder_picker_footer_lists_the_keys ... ok
test result: ok. 20 passed; 0 failed; 0 ignored; 0 measured; 1171 filtered out
$ cargo clippy -p vr-ide --all-targets -- -D warnings      → Finished, no warnings
$ run-heavy.sh cargo clippy -p vr-ide --all-targets --no-default-features -- -D warnings  → nodef exit=0
$ run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'  → guard exit=0
```
Full log: `qa-artifacts/T5/guard.log`. Window + --tui run: phase B (the popup cannot be reached before the wiring).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| one-line input | capabilities.md | reused `ui::dialog::LineInput` |
| folder listing | `vr_fs::Tree::children`, `slash::DirListing` | not reused. Tree lists files too and needs a root and ignore rules. DirListing is private, swallows errors (so no notice row) and caps at 1000 entries including files. The new `read_folders` keeps DirListing's link rule (stat only links). |
| off-UI-thread read | `app_workspace::run_ws_job` / `JOB_WAIT` | same pattern (thread + `recv_timeout` + later drain), kept inside the picker because `run_ws_job` is bound to App and has a single slot |
| left path shortening | `ui::status_bar::shorten_left` | reused |
| right cut with … | `ui::explorer::fit` | reused |
| safe labels | `ui::safe_text::sanitize` | reused |
| lexical normalisation | `workspace::normalize` | reused |
| folder colour, popup colours | `Theme::explorer(Folder)`, `popup`, `popup_border`, `input`, `list_selected`, `button[_selected]` | reused |
| SEC-16 private folders | `slash::in_accounts` | same rule, as a `private` list (the caller passes the accounts dir) |

## Rule compliance (phase A)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status`: 2 new modules + 15 snapshots + 2 `mod` lines only; no forbidden file touched |
| BASE-2 | pass | API as briefed: result enum `PickOutcome` for two callers, start dir as a parameter (`start_dir`); documented above |
| BASE-3 | pass | first run: 6 real failures (Progress); the red-proof mutation of the non-blocking read hung the test |
| BASE-4 | pass | output above + `qa-artifacts/T5/guard.log` |
| BASE-5 | pass | clippy and guard through run-heavy.sh; nothing left running |
| BASE-6 | pass | English, comments explain why |
| BASE-9 | pass | typed path normalised lexically; private dirs refused after canonicalize (`folder_picker_lists_links_to_folders_and_hides_private_folders`); labels sanitised; reads capped at READ_LIMIT |
| BASE-10 | pass | only `cargo test -p vr-ide folder_picker` + guard |
| BASE-11 | pass | no stash/checkout/restore |
| BASE-14 | pass | long runs as background tasks with the turn ended; no polling loop |
| BASE-16 | pass | `## Reuse` table; capabilities.md line added |
| BASE-19 | pass | notes created before the code; progress lines |
| BASE-24 | pass | no git add/commit |
| BASE-25 | pass | guard run exactly as written, exit 0 |
| BASE-32 | pass | D5 (in-IDE popup; window and --tui share the ratatui frame); D3 hook exposed, not built |
| BASE-35 | pass | USER-5: ctrl+o / ctrl+t / plain keys, no alt, footer lists them (`folder_picker_footer_lists_the_keys`); USER-3: no mockup round; USER-4: nothing outside the repo |
| BASE-38 | pass | `rustfmt` run only on the 2 new files |
| BASE-51 | pass | mutation copy at `qa-artifacts/T5/folder_picker.rs.orig`, restored with cp, `cmp` identical |
| COST-1 | pass | heavy runs through run-heavy.sh |
| COST-8 | pass | files written whole, edits batched |
| COST-9 | pass | no background task left running |
| COST-10 | pass | related set = the two new modules' tests (no other test mentions them) |
| COST-13 | pass | scratch files only in `qa-artifacts/T5/` |
| COST-15 | pass | snapshots generated once, after the code was final |
| COST-16 | pass | full guard output in `qa-artifacts/T5/guard.log`, trimmed here |
| AC-8 | pass (component) | tests above cover: start in home or the active root's parent, sorted folders, hidden toggle, enter/backspace/`..`, filter, typed or pasted path with `~`, ctrl+o and the button, esc, click/double click/wheel, unreadable/missing/not-a-folder notice rows, left-shortened path, 80x24/120x40/40x12 snapshots, non-blocking read. Reaching it in the window and --tui: phase B |
| AC-2 | n-a (phase A) | wiring waits for "T1 committed" |

n-a: BASE-7 (no commit) · BASE-8 (no new dependency) · BASE-12, BASE-13, BASE-17, BASE-18 (nothing written outside the repo, nothing deleted, no installs, no sub-agents) · BASE-15 (no process stopped) · BASE-20 (nothing removed) · BASE-21, BASE-40, BASE-41 (no secrets, no outward writes) · BASE-22 (module names follow `ui/palette.rs`; no config keys) · BASE-23 (one entry path until phase B) · BASE-26, BASE-28, BASE-39, BASE-44 (no rewrite, third-party code, schema or fake adapter) · BASE-27, BASE-29, BASE-30, BASE-31, BASE-33, BASE-37, BASE-42, BASE-43, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50 (no shared data, browser, container, target system, runtime defect, test settings, access rules, fixed values, machine state or verifier role) · BASE-34 (nothing blocked) · BASE-36 (inside the IDE's app scope) · BASE-45 (AC-8 is in 01_spec.md) · COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-11, COST-12, COST-14, COST-17, COST-18, COST-19, COST-20, COST-21 (no browser, no e2e, no audit, no CI, no images; not the qc or leader role)

## Phase B (wiring, after "T1 committed"; base = merge f9ca20d)
### Progress
- read: `App::add_workspace_action` (T1 interim body), `route_key` / `handle_paste` / `route_mouse`, `ws_open` → `App::open_folder_or_workspace`, `drain_ws_job`, `background_pass`, T1's `empty_workspace_tests.rs`
- red: replaced T1's `the_add_workspace_button_and_its_key_open_the_command_line` with 6 new tests in `empty_workspace_tests.rs`. They failed first: compile errors, because `App.folder_picker` and `PickFor` did not exist yet.
- code: the edits listed below
- red-proof (BASE-51): the `PickFor::OpenWorkspace` arm was mutated to skip `open_folder_or_workspace` → `a_folder_picked_in_the_popup_opens_as_the_workspace` and `a_pick_with_unsaved_work_asks_first` FAILED. File restored from `qa-artifacts/T5/app_workspace.rs.orig`, `cmp` identical.
- related tests, both clippy runs and the guard: green. Real `--tui` and window runs: green (below).

### Files changed (phase B)
- `crates/vr-ide/src/app_workspace.rs`
  - `add_workspace_action` now calls `open_folder_picker("Add Workspace", PickFor::OpenWorkspace)`.
  - new `open_folder_picker(title, why)`: closes the palette and the explorer menu; starts in `start_dir(home, active_root)`; private = `ai::accounts::accounts_dir(state)`; sets `modal_since`.
  - new `answer_folder_picker(outcome)`: a pick closes the popup and calls `open_folder_or_workspace(path)`, the same call `ws_open` makes, so the switch question, unsaved question, recent list and index start all come from it; an error becomes the notice `Add workspace: …`.
  - `drain_ws_job` also holds a late answer while the picker is open.
- `crates/vr-ide/src/app.rs`
  - field `folder_picker: Option<(FolderPicker, PickFor)>`
  - the picker counts as modal for the Enter guard
  - keys, paste and mouse go to the picker right after the dialog (modal: a click outside it does nothing)
- `crates/vr-ide/src/ui/mod.rs`: drawn after the palette, before the dialog, in both the normal and the full-screen SSH branches.
- `crates/vr-ide/src/event_loop.rs`: `background_pass` polls the picker and sets `dirty` when a slow folder answers.
- `crates/vr-ide/src/folder_picker.rs`: `pub enum PickFor { OpenWorkspace }`; T2 adds its variant and its arm in `App::answer_folder_picker`.
- `crates/vr-ide/src/empty_workspace_tests.rs`: T1's AC-2 command-line test and its now unused `palette_input` helper removed (BASE-20: the only users were in that test); 6 tests added:
  - `the_add_workspace_button_and_its_key_open_the_folder_picker`: click at 3 sizes, shift+f1, Esc, the Cancel button, a click outside the button, start in home
  - `a_folder_picked_in_the_popup_opens_as_the_workspace`: paste + Enter + Enter, then ctrl+o or the Open button at 40x12; no question; the second open starts in the parent; picking the same folder again gives the `/ws open` notice
  - `a_refused_pick_is_reported_and_changes_nothing`
  - `a_pick_with_unsaved_work_asks_first`: the `/ws open` question
  - `the_folder_picker_is_modal`: F1, typing, paste and welcome clicks stay in the popup; run from the palette, the popup replaces it
  - `the_background_pass_picks_up_a_slow_folder`
- I did not touch keymap.toml (T8), README/docs (T4), or ai/* and ui/ai_view.rs (T3/T2).

### API for T2 ("+ Add folder…")
`app.open_folder_picker("Add Folder", PickFor::AiAddFolder { .. })`. Add the variant to `folder_picker::PickFor` and the arm to `App::answer_folder_picker`. That arm runs the `/ws add` rules (`App::add_root_checked`) and then starts the session. Routing, drawing, polling and modality are already shared.

### Real runs (final build, `target/debug/vr-ide` built after the last code change; temp HOME / XDG / VR_IDE_CONFIG_DIR / VR_IDE_STATE_DIR under `qa-artifacts/T5/{t,w}`)
- `--tui --session` in a pty at each size (`qa-artifacts/T5/tui.py` → `tui.result`):
  ```
  A-keys-pick 80x24: opened=True listed=True exit=0 ['roots = [".../T5/t/base/proj"]']
  B-click-cancel 80x24: click_opened=True exit=0 ['roots = []']
  A-keys-pick 120x40: opened=True listed=True exit=0 ['roots = [".../T5/t/base/proj"]']
  B-click-cancel 120x40: click_opened=True exit=0 ['roots = []']
  A-keys-pick 40x12: opened=True listed=True exit=0 ['roots = [".../T5/t/base/proj"]']
  B-click-cancel 40x12: click_opened=True exit=0 ['roots = []']
  ```
  - Run A: shift+f1 (`ESC[1;2P`) → popup; bracketed paste of `<base>` + Enter → `proj/` listed; Enter into proj; ctrl+o picks it; ctrl+q → session.toml names proj.
  - Run B: an SGR mouse click on the welcome's `+ Add workspace` (its cell is read from the welcome snapshot of that size) → popup; Esc; ctrl+q → session.toml has no roots.
- Window `--session` on Xwayland :0, resized to each cell size, input sent only to our own pid's window (`qa-artifacts/T5/window_run.sh`, `wdrive.py`, `xin.py` reused from T1) → `window.result`:
  ```
  80x24: cell=9x18 button=(5,4) exit=0 roots = [".../T5/w/base/proj"]
  120x40: cell=9x18 button=(5,4) exit=0 roots = [".../T5/w/base/proj"]
  40x12: cell=9x18 button=(4,3) exit=0 roots = [".../T5/w/base/proj"]
  ```
  - Screenshots per size `qa-artifacts/T5/<size>_{1_welcome,2_picker_key,3_cancelled,4_picker_click,5_in_proj,6_workspace}.png`: shift+f1 opens the popup, Esc closes it, a click on the button reopens it, the typed path is followed, ctrl+o opens the workspace.
  - The first window run (`window.result.run1`) lost XTest keystrokes at 40x12: the input showed `/home/` and ctrl+o picked `/home`. The rerun at all three sizes was correct. I take it as a flake of the input injection: the `--tui` run and the unit tests type the same path at 40x12 without loss.
- Nothing left running: every window and pty child exited (exit=0); each watchdog subshell was killed by the script that started it.

### Commands + output (phase B, final code)
```
$ run-heavy.sh env -u BROWSER cargo test -p vr-ide --lib -- folder_picker:: empty_workspace_tests:: welcome_tests:: workspace_ui_tests::
test result: ok. 101 passed; 0 failed; 0 ignored; 0 measured; 1116 filtered out; finished in 0.68s
$ run-heavy.sh cargo clippy -p vr-ide --all-targets -- -D warnings                      → clippy exit=0
$ run-heavy.sh cargo clippy -p vr-ide --all-targets --no-default-features -- -D warnings → nodef exit=0
$ run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings' → guard exit=0
```
Logs: `qa-artifacts/T5/{related,clippy,guard,build}.log`. (The brief's command form `cargo test … folder_picker:: empty_workspace_tests:: …` is refused by cargo, which takes only one filter before `--`, so the filters went after `--`.)

### Rule compliance: phase B updates (other rows as in phase A)
| Rule | Status | Evidence |
|---|---|---|
| AC-2 | pass | `empty_workspace_tests::the_add_workspace_button_and_its_key_open_the_folder_picker` (click at 120x40 / 80x24 / 40x12, shift+f1), `a_folder_picked_in_the_popup_opens_as_the_workspace`, `a_pick_with_unsaved_work_asks_first` (same `/ws open` question), `a_refused_pick_is_reported_and_changes_nothing`; real runs `tui.result`, `window.result` + screenshots. Red by mutation. |
| AC-8 | pass | component tests (phase A) + wiring tests above; window and `--tui` real runs at 80x24, 120x40, 40x12: open by key and by click, list, path, pick, cancel |
| BASE-1 | pass | phase B diff: app.rs, app_workspace.rs, event_loop.rs, ui/mod.rs, folder_picker.rs, empty_workspace_tests.rs only |
| BASE-3 | pass | new tests failed first (compile: missing field and enum); a behaviour mutation failed 2 tests |
| BASE-4 | pass | output above + logs |
| BASE-5 / COST-1 / COST-9 | pass | runs through run-heavy.sh; all windows and pty children exited; nothing left running |
| BASE-14 | pass | long runs as background tasks with the turn ended |
| BASE-20 | pass | removed `palette_input` and T1's AC-2 test after a grep: no other user |
| BASE-23 | pass | every entry path tested: button click, shift+f1, palette command `workspace.add_workspace` (`the_folder_picker_is_modal`); window and `--tui` |
| BASE-25 | pass | guard exactly as written, exit 0 |
| BASE-32 | pass | D5: the popup replaces D2's command line; pick → `/ws open` path; D3 hook `PickFor` for T2 |
| BASE-35 | pass | USER-4: temp HOME/XDG only, input only to our own window; USER-5: keymap untouched, popup keys ctrl/plain |
| BASE-46 | pass | real runs on the build made after the last code change (`build.log`); no code edit after them |
| BASE-51 | pass | `qa-artifacts/T5/app_workspace.rs.orig`, restored with cp, `cmp` identical |
| COST-3 | pass | scripts use fixed settle sleeps for GUI/pty input only, no polling loop |
| COST-13 | pass | scripts in `qa-artifacts/T5/` |

DONE T5.

## Quick pass 1
1. Private pick: `App::open_folder_or_workspace` (crates/vr-ide/src/app_workspace.rs) now refuses a path at or under the accounts folder with `WorkspaceError::Private` ("private folder: ... cannot be opened", crates/vr-ide/src/workspace.rs), reusing `slash::in_accounts` (now `pub(crate)`). Covers ctrl+o, the Open button and `/ws open`. Tests: `empty_workspace_tests::a_pick_at_or_under_the_accounts_folder_is_refused`, `slash_tests::ws_open_refuses_the_accounts_folder_and_what_is_under_it`.
2. Reads: `FolderPicker::go_to` (crates/vr-ide/src/folder_picker.rs) reuses the running read when the dir is already loading, and refuses a new read with a Failed notice when `MAX_READS` (4) reader threads are running (`InFlight` guard counter). Test: `folder_picker_reads_in_flight_are_bounded_and_not_repeated` (fake spinning reader).
Red first: 3 tests failed (`qa-artifacts/T5/q1_red.log`). Green: 96 passed, 0 failed (`q1_green.log`); clippy -p vr-ide exit 0; guard (fmt + workspace clippy) exit 0 after rustfmt of folder_picker.rs (`q1_guard.log`). No red-proof mutation file copies were needed (red was by test-before-code). Nothing left running; nothing staged or committed.
