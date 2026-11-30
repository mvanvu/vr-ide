# Review T1 — Zero-folder workspace, empty `--session` start, welcome Add workspace button

Mode: code + correctness + user-file safety + design QA (TUI). Diff: `rule-checks.sh task-diff T1 -- crates/` (base c3bf26d) + untracked `empty_workspace_tests.rs` and the three `welcome_no_folder_*` snapshots.

## Findings

No blocker, no major.

[minor] crates/vr-ide/src/app.rs:471 — `App::root_or_notice` is dead code, and the "add a folder first" notice is written three times
Scenario: nothing calls `root_or_notice`. The same check-and-warn logic is written again as `commands/explorer.rs:1000 no_folder`, `commands/find.rs:436 project_needs_folder`, and inline in `ai/mod.rs:571`. If T2/T3/T5 add more guards, each one may word its notice differently. No change a user can see today.
Fix: either delete `root_or_notice`, or add one helper `App::needs_folder(&mut self, what) -> bool` and call it from all three places (BASE-16, minor).

[minor] crates/vr-ide/src/commands/explorer.rs:1067-1075 — rename, move and trash (`below_root` / `below_root_of`) skip the new zero-root guard in `within()`
Scenario: with zero roots, `root_for` returns `""`, and `vr_fs::ensure_within("", p)` refuses only because `std::path::absolute("")` returns an error on an empty path. Today nothing can reach this, because with no rows there is nothing to select, and `/rename` needs `workspace.root_of`. The guarantee still rests on a std-library detail rather than on the explicit check that `within()` has.
Fix: return `Err(NO_FOLDER)` at the top of `below_root_of` when `app.explorer.roots.is_empty()`, the same as in `within()`. Defensive hardening only.

### User-file safety (verified, no finding)
Every write, rename, copy, move or trash in the crate goes through `commands/explorer.rs`:
- create, copy and paste use `within()`, which now refuses when there are zero roots.
- `answer_move` resolves its target through `within()`.
- rename, move and trash use `below_root`. It calls `ensure_within("")`, which returns an error, so the process cwd is never used.
- `/rename` (`slash.rs:1152`) needs `workspace.root_of(path)`.

The slash commands have no other destructive file operation. `App::resolve` / `work_dir` (home) affects only opening and saving a path the user typed, which AC-3 allows ("use home").

### Design QA (snapshots 120x40, 80x24, 40x12 + `w1_empty_welcome.png`, `w2_ws_open.png`)
- The layout is minimal and dense, like nvim. "No folder open" sits in place of the root line, with one button row beneath it; START and the monitor are unchanged.
- The button uses the theme token `button_selected`; there are no hard-coded colours, and a test checks the button's background colour.
- The key hint uses `head`. Nothing is clipped at 40x12.
- At 80x24 and 120x40, "No folder open" appears both on the welcome screen and in the status bar. The redundancy is acceptable and not filed.

## Rule check T1
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | `cli.rs:224` returns `Workspace::empty()`; `session.rs:225` (no session, ignored or corrupt session → empty); `primary()`/`active_root()` now return `Option` (the compiler forced every caller to handle it); no `roots()[0]` left outside tests; `rebuild` underflow fixed (`explorer.rs:413`); title `vr-ide` (`app.rs:439`); explorer hint (`ui/explorer.rs:46`); `empty_workspace_tests::{every_command…, every_slash_command…, explorer_keys…, the_startup_steps…}` |
| AC-2 | pass | One function, `App::add_workspace_action` (`app_workspace.rs:60`), reached by the click (`app.rs:1605`) and by the command `workspace.add_workspace` → shift+f1; `/ws open ` with the cursor at 9 (test, 3 sizes); interim body per D2/D5 |
| AC-3 | pass | `/ws open` dir and `.vr-workspace`, `/ws add`, and a recent row, all without the question (test); terminal, `/run`, `/ssh`, completion use `work_dir()` = home; search, replace, AI, and explorer new/paste give one notice; git label `None` |
| AC-4 | pass | `session_tests::a_window_without_a_folder_saves_none_and_restores_empty` (`roots = []` → empty → add → restored); regression `session_restores_roots_tabs_explorer_and_terminal_layout` unchanged |
| User-file safety (zero roots) | pass | See the section above; `new_entries_without_a_folder_say_so_and_create_nothing` covers new, new file, new folder and paste |
| USER-5 (shift+f1) | pass | `keymap.toml:93`: one key, F-key + shift (pattern already used by shift+f5/f7/f12), no alt, not ctrl+shift+letter, reachable on a legacy terminal, used by no other binding (grep) |
| BASE-16 | pass (minor note) | Reuses `open_slash`, `open_recent_workspace`, `button_selected`; the duplicate notice helpers are filed as minor above |
| BASE-25 | pass | `qa-artifacts/T1/guard.log`: fmt + clippy `-D warnings`, `guard exit 0` |
| BASE-3 / red→green | pass | Notes: compile red (`Workspace::empty`), 5 failing `empty_workspace_tests` (underflow panic at `explorer.rs:413`), mutation proofs kept in `qa-artifacts/T1/red/` |

## Files read
- crates/vr-config/defaults/keymap.toml — read
- crates/vr-config/tests/config.rs — read
- crates/vr-ide/src/ai/mod.rs — read
- crates/vr-ide/src/ai_tests.rs — read
- crates/vr-ide/src/app.rs — read
- crates/vr-ide/src/app_workspace.rs — read
- crates/vr-ide/src/cli.rs — read
- crates/vr-ide/src/commands/completion.rs — read
- crates/vr-ide/src/commands/explorer.rs — read (plus the file-operation section 885-1610 for confinement)
- crates/vr-ide/src/commands/find.rs — read
- crates/vr-ide/src/commands/slash.rs — read (plus `/rename` 1145-1170)
- crates/vr-ide/src/commands/ssh.rs — read
- crates/vr-ide/src/commands/terminal.rs — read
- crates/vr-ide/src/commands/workspace.rs — read
- crates/vr-ide/src/empty_workspace_tests.rs — read
- crates/vr-ide/src/explorer_tests.rs — read
- crates/vr-ide/src/git.rs — read
- crates/vr-ide/src/git_tests.rs — read
- crates/vr-ide/src/lib.rs — read
- crates/vr-ide/src/main.rs — read
- crates/vr-ide/src/search_tests.rs — read
- crates/vr-ide/src/session.rs — read (plus `terminal_dir`)
- crates/vr-ide/src/session_tests.rs — read
- crates/vr-ide/src/ui/explorer.rs — read
- crates/vr-ide/src/ui/status_bar.rs — read
- crates/vr-ide/src/ui/tests/welcome_tests.rs — read
- crates/vr-ide/src/ui/tests/snapshots/*welcome_no_folder_{120x40,80x24,40x12}.snap — read
- crates/vr-ide/src/ui/welcome.rs — read
- crates/vr-ide/src/workspace.rs — read (plus `from_paths`)
- crates/vr-ide/src/workspace_tests.rs — read
- crates/vr-ide/src/workspace_ui_tests.rs — read
- crates/vr-fs/src/ops.rs `ensure_within` / `absolute` — callee, read

APPROVED

## Re-check round 1

Scope: the round's diff in app.rs, commands/explorer.rs, commands/find.rs, ai/mod.rs and empty_workspace_tests.rs (notes `## Round 1`), plus the callers of `start_index` that the change touches.

### Earlier findings
- Minor 1: fixed. `App::needs_folder` (`app.rs:471`) replaces the dead `root_or_notice`. Explorer New / New File / New Folder (`explorer.rs:977`, `:991`), `find.rs:373` and `:402`, and `ai/mod.rs:571` call it. `open_tool` (`ai/mod.rs:704`) still returns its `Err`, which is correct because that path reports through the command line.
- Minor 2: fixed. `below_root_of` (`explorer.rs:1065`) returns `NO_FOLDER` first. The developer's red run (`rename_in` with an explicit root renamed a file) shows the gap was real when the function is called directly.
- Explicit-root sweep: I checked every `pub` file operation in `commands/explorer.rs`. None can act with zero roots.
  - `answer_new` checks `within()`.
  - `answer_rename` and `rename_in` check `below_root_of`.
  - `answer_move` checks `within()` and then `below_root`.
  - `answer_trash` checks `below_root`.
  - `prompt_new_in` only opens a dialog.
  - `reveal_path` and `folder_under_cursor` do not write.
  - The test `rename_move_and_trash_without_a_folder_refuse_with_the_no_folder_message` covers rename, trash and move.

### New finding

[major] crates/vr-ide/src/app_workspace.rs:505 (together with `app.rs:1830`) — the first folder or workspace opened from an empty window gets no file index until go to file is opened
Scenario:
1. `vr-ide --session` starts with no saved session. `start_index` (main.rs:190, window_frontend.rs:421) now returns at once, so `file_index` and `index_rx` both stay `None`.
2. The user runs `/ws open <proj>` or `/ws add <proj>`, or clicks the welcome button.
3. `roots_changed` rebuilds the index only `if self.file_index.is_some() || self.index_rx.is_some()`, so nothing is built.
4. The welcome dashboard shows `master` without `· N files` (`ui/welcome.rs:417`; the multi-root rows read `root_files`, which is empty too), and it stays that way until the user presses ctrl+p.

Compare `qa-artifacts/T1/w4_workspace.png` (after `/ws open` from empty: "master", no count) with `w5_restored.png` (the same folder on a normal start: "master · 1 file"). The gap was already there in round 0, because the index of zero roots ended in an error and left both fields `None`. Round 1 makes it certain, and I missed it in the first review. AC-3 asks for "a working workspace" and AC-4 for "as today".
Fix: keep a flag such as `index_wanted: bool`, set by `start_index` even when it returns early with no folder, and have `roots_changed` also rebuild when `index_wanted && !self.workspace.is_empty()`. Add a test to `empty_workspace_tests`: empty app → `start_index()` → `/ws add <dir>` → `index_rx.is_some()`, and after draining, `file_index` is `Some`.

### Rule check T1 (changed rows)
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | D-1: no empty "go to file:" notice (`an_empty_start_builds_no_index_and_shows_no_notice`) |
| AC-3 | fail | No index or file count after the first folder from empty (finding above); the needs-folder notices pass |
| User-file safety | pass | Explicit-root sweep above |
| BASE-16 | pass | One `needs_folder` helper; dead code removed |
| BASE-3 / red→green | pass | `r1/red1.log` (compile), `r1/red2.log`, mutation `r1/mut-empty-error.log` |

CHANGES_REQUESTED

## Re-check round 2

Scope: the round's diff in app.rs, app_workspace.rs and empty_workspace_tests.rs (notes `## Round 2`).

- Major (re-check round 1): fixed.
  - `start_index` sets `index_wanted` before its early return (`app.rs:1834`).
  - `roots_changed` rebuilds when `index_wanted || file_index.is_some() || index_rx.is_some()` (`app_workspace.rs:505`).
  - `/ws open` and switch-workspace, `/ws add`, a recent row and the Add workspace path all reach `roots_changed`, so the first folder from an empty window is indexed and the dashboard's file count follows.
- Nothing new opened:
  - The flag stays `false` until the first `start_index`, which `main.rs:190` and `window_frontend.rs:421` call after the first frame and go to file calls on open. So a window with folders, and tests that change roots before indexing, behave as before.
  - An empty window still starts no build (`an_empty_start_builds_no_index_and_shows_no_notice` is unchanged).
- Test: `the_first_folder_in_an_empty_window_is_indexed` asserts that a build starts, that `file_index` is `Some` after draining, and that there is no "go to file" notice. The red run is in `r1/r2-red.log`.

| Rule | Result | Evidence |
|---|---|---|
| AC-3 | pass | `app_workspace.rs:505`, `app.rs:1834`, the test above |
| BASE-3 / red→green | pass | `qa-artifacts/T1/r1/r2-red.log` |
| BASE-25 | pass | `r1/r2-guard.log` `guard exit 0` (per the notes) |

APPROVED
