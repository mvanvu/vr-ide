# T1 Zero-folder workspace, empty `--session` start, welcome Add workspace button
Skills called: ai-dev-team:implementation, ai-dev-team:ui-ux-design (TUI rules only; loaded per brief, no web pack applies).
Task base: c3bf26dc7e97cacabf7404c2bbd9336982ab317b. No git stage / commit / checkout.

## Progress
- read: spec, decisions D1–D3, capabilities, profile, workspace/app/session/cli/welcome/explorer code
- red: `workspace::tests::an_empty_workspace_has_no_primary_or_active_root` (compile red: no `Workspace::empty`)
- code: `Workspace::empty`, `primary()/active_root() -> Option<&Root>` (compiler-driven audit of every caller), `App::{root, active_root}` -> Option, `App::work_dir`, `NO_FOLDER`, `session::start(dir)` empty, cli `--session` empty
- red: `empty_workspace_tests` first run: 5 failed (panic `commands/explorer.rs:413` `rows.len() - 1` underflow on every explorer path; search gave no notice) -> green
- leader notes applied: one action fn `App::add_workspace_action` (button click + `workspace.add_workspace` / shift+f1); welcome `ACTIONS` list, one button per row, room for AI + SSH
- red-proof mutations (BASE-51; copies in `qa-artifacts/T1/red/`, restored with `cp`, `cmp` clean): session empty start, AI guard, search guard, explorer new/paste guard, button click
- snapshots `welcome_no_folder_{120x40,80x24,40x12}` written once after code was final
- crate tests + guard + no-default-features clippy (run-heavy); real window run (3 starts)

## Files changed
- `crates/vr-ide/src/workspace.rs` — `Workspace::empty()`; `primary()` / `active_root()` return `Option<&Root>`; `display_path` / `label` defined with zero roots (full path / "").
- `crates/vr-ide/src/app.rs` — `root() -> Option<&Path>`, `active_root() -> Option<&Root>`, `work_dir()` (active root, else $HOME, else `/`), `root_or_notice()`, `NO_FOLDER`; title `vr-ide` with no folder; explorer built with no root; `resolve` / monitor branch safe; welcome click dispatch on `WelcomeHit` (button -> `add_workspace_action`).
- `crates/vr-ide/src/app_workspace.rs` — `App::add_workspace_action()` (interim: command line `/ws open `, cursor at end; T5 replaces the body); `remember_workspace` skips an empty workspace; the first folder of an empty window goes into the recent list (`remember_first_folder`).
- `crates/vr-ide/src/session.rs` — `start(dir)` (home param gone): no / unreadable / ignored session -> `Workspace::empty()`; a session saved with `roots = []` restores empty; notices say "started without a folder" (corrupt file still kept as `session.toml.bad`); terminal folder fallbacks use `work_dir()`.
- `crates/vr-ide/src/cli.rs`, `main.rs` — `--session` starts from `Workspace::empty()`; `session::start(&state_dir)`.
- `crates/vr-ide/src/ui/welcome.rs` — `WelcomeHit::{Recent, AddWorkspace}`, `ACTIONS` / `Action`, `ADD_WORKSPACE(_COMMAND)`, `NO_FOLDER_LINE`; empty state: "No folder open" + action list (theme `button_selected` colours, key beside it) in the column layouts and the compact one; dashboards with folders unchanged.
- `crates/vr-ide/src/ui/explorer.rs` — empty explorer draws `No folder open` / `shift+f1: add one`.
- `crates/vr-ide/src/ui/status_bar.rs` — no folder: ` No folder open` instead of an empty label.
- `crates/vr-ide/src/commands/explorer.rs` — `rebuild` no underflow with zero rows; `within` refuses with no roots (no op ever confined to an empty root = process cwd); new file / folder / New ask: one notice, no prompt.
- `crates/vr-ide/src/commands/find.rs` — project search (search.project, replace_project, ctrl+f File->Project) without a folder: one notice.
- `crates/vr-ide/src/commands/{completion,slash,ssh,terminal}.rs`, `git.rs` — bases / cwd from `work_dir()` (home with no folder); `/ws remove` with no arg and no folder -> error text; git status label `None`.
- `crates/vr-ide/src/commands/workspace.rs` — command `workspace.add_workspace` ("Workspace: Add Workspace…") -> `add_workspace_action`.
- `crates/vr-ide/src/ai/mod.rs` — MINIMAL guard only (T3 works in ai/*): `open_picker` warns `AI: add a workspace folder first…` and returns; `open_tool` returns that error. 8 lines; T2 replaces with the folder step.
- `crates/vr-config/defaults/keymap.toml` — `"shift+f1" = "workspace.add_workspace"` (USER-5: one key, F key + shift, not legacy-unreachable, not used elsewhere; ctrl+t / ctrl+u / ctrl+f1..f5 are on the removed list, every free ctrl letter is taken).
- Tests: new `crates/vr-ide/src/empty_workspace_tests.rs` (13 tests); `ui/tests/welcome_tests.rs` (+2, 3 snapshots); `session_tests.rs` (+1 AC-4 test, 3 tests rewritten for D1, `launch_plain` helper; `launch` keeps the old "home window" for the other tests); `cli.rs` test rewritten for D1; `workspace.rs` (+1); `ai_tests.rs` `session_window` helper gives `home` when empty (1 hunk, keeps those AI tests' meaning); signature follow-ups in `explorer_tests.rs`, `git_tests.rs`, `search_tests.rs`, `workspace_tests.rs`, `workspace_ui_tests.rs` (+ default-key assertion); `crates/vr-config/tests/config.rs` (KEYSET + KNOWN).

## Tests added
- `empty_workspace_tests::{an_empty_window_draws_the_welcome_screen_and_an_empty_explorer, explorer_keys_and_clicks_without_a_folder_do_nothing, every_command_runs_without_a_folder (all registered commands, 3 sizes), every_slash_command_runs_without_a_folder (all but /q, /q!, /ssh; no arg + 2 sample args), the_add_workspace_button_and_its_key_open_the_command_line, an_empty_window_opens_a_workspace_four_ways_without_a_question, a_terminal_without_a_folder_starts_in_the_home_folder, features_that_need_a_folder_say_so_once (search, replace, ai.new, /ai, /ai <tool>), run_without_a_folder_types_into_a_terminal_in_the_home_folder, the_first_folder_fills_the_explorer_and_the_recent_list, the_startup_steps_run_without_a_folder, new_entries_without_a_folder_say_so_and_create_nothing}`
- `ui::tests::welcome_tests::{welcome_without_a_folder_snapshots, welcome_without_a_folder_shows_the_add_workspace_button_and_its_key}`
- `session_tests::{a_window_without_a_folder_saves_none_and_restores_empty, session_without_a_saved_one_starts_without_a_folder, a_corrupt_file_gives_one_notice_starts_without_a_folder_and_is_kept_as_bad}`; regression `session_restores_roots_tabs_explorer_and_terminal_layout` unchanged and green
- `workspace::tests::an_empty_workspace_has_no_primary_or_active_root`, `cli::tests::cli_session_flag_starts_without_a_folder`

## Primary / roots()[0] audit (AC-1)
Signature change made the compiler list every caller; each now well-defined: app.rs (explorer init, root, active_root, resolve, monitor branch), session.rs (terminal_dir, snapshot folders), main.rs (start), commands/completion.rs ×2, slash.rs (split_path_arg, ws_remove), ssh.rs active_base, terminal.rs (new_tab_dir, restart), git.rs status_label, ui/welcome.rs root_line, workspace.rs (active_root, display_path, label). Non-compile risks found by grep / sweep: `Explorer::rebuild` underflow, `Explorer::root()` = "" consumers (`root_for`/`within`/`target_dir` -> guarded), `remember_workspace` (empty entry), status bar / tab bar label. No `roots()[0]`, `paths()[0]` left in non-test code.

## Commands run + result (trimmed)
- `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide -p vr-config -j 4` (guard map for crates/vr-ide/**, crates/vr-config/**) — log `qa-artifacts/T1/test.log`:
  vr-config: `17 passed`, `29 passed`, `8 passed`; vr-ide: `1177 passed; 3 failed; 7 ignored`
  failures: `workspace_ui_tests::workspace_palette_commands_open_their_slash_command` (mine: asserted no default key for workspace commands) -> fixed, rerun green;
  `not mine: ai_tests::claude_gets_browser_env`, `ai_tests::an_unusable_vr_ide_path_gives_no_browser_and_one_notice` — `left: "unset" right: "…/vr-ide-login.claude.fixecom_1"`: this agent runs inside a vr-ide claude session with `BROWSER` set; `env -u BROWSER cargo test … those two` -> `2 passed`. Environment, not code.
- final related run: `cargo test -p vr-ide --lib -- empty_workspace_tests:: workspace_ui_tests:: session_tests:: ui::tests::welcome_tests:: workspace::tests:: cli::` -> `test result: ok. 115 passed; 0 failed`; `cargo test -p vr-config` -> `17 passed`, `29 passed`, `8 passed`
- guard, exactly as the profile writes it: `$TEAM_BIN/run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'`
  ```
      Checking vr-ide v0.1.0 (/home/rainy/DEV/vr-ide/crates/vr-ide)
      Finished `dev` profile [unoptimized + debuginfo] target(s) in 8.31s
  guard exit 0
  ```
  (first guard run failed on 2 clippy lints in my new test file — unnecessary to_string, type complexity — fixed.)
- `$TEAM_BIN/run-heavy.sh cargo clippy -p vr-ide --all-targets --no-default-features -- -D warnings` -> `Finished … nodef exit 0`
- `$TEAM_BIN/run-heavy.sh cargo build -p vr-ide` -> `build exit 0`
- rustfmt only on the changed .rs files (BASE-38); `cargo fmt --all --check` clean.
- Real window run `qa-artifacts/T1/window_run.sh` (temp HOME / XDG / VR_IDE_STATE_DIR / VR_IDE_CONFIG_DIR, Xwayland :0, keys to our own pid's window) -> `qa-artifacts/T1/window.result`:
  ```
  run1 title= "vr-ide"      run1 exit=0   run1 session roots: roots = []
  run2 title= "vr-ide"      run2 exit=0   run2 session roots: roots = [".../T1/w/proj"]
  run3 title= "vr-ide — .../T1/w/proj"  run3 exit=0
  ```
  Screens: `w1_empty_welcome.png` (No folder open + pink `+ Add workspace` button + `shift+f1`, status bar "No folder open"), `w2_ws_open.png` (shift+f1 -> Command Palette `> /ws open`), `w3_second_start.png` (empty again), `w4_workspace.png` (after `/ws open <proj>`), `w5_restored.png`. The orange BROWSER notice in the shots is the agent's inherited env, not the build.
- TestBackend snapshots: `crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_no_folder_{120x40,80x24,40x12}.snap`.

## Deviations / choices
- The Add workspace button shows only without a folder (with folders the dashboard is unchanged; `/ws open` and the new command still work there).
- `/run`, a new terminal, `/ssh` relative paths and path completion work from the home folder; project search / replace, AI start and explorer new / paste say `…: add a workspace folder first (/ws open or /ws add)` once.
- Notice texts of an ignored / unreadable session changed from "opened ~/" to "started without a folder" (D1). Default key added: shift+f1 (T4 should list it in the README key table, and the empty start / Add workspace button).
- `Workspace::remove` still refuses the last root (spec does not ask to remove to zero).
- Leader notes (mid-task): button + key go through `App::add_workspace_action` (interim body, not polished); `ui::welcome::ACTIONS` takes the AI / SSH buttons (append an `Action`, a `WelcomeHit` variant and an arm in `App::handle_mouse`); vertical list so three fit at 80x24 (START moves down 2 rows) and 40x12 (monitor moves down; key hints shrink). No folder_picker* files created.

## Out-of-scope issues noticed
- `ai_tests` BROWSER tests depend on the caller's `BROWSER` env (fail when run inside a vr-ide claude session).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| command line prefilled | capabilities (`commands/workspace.rs open_slash`) | reused `open_slash(app, "/ws open ")` |
| welcome click areas | `App.welcome_hits`, `ui::welcome::render` | extended (enum `WelcomeHit`) |
| button look | theme tokens | `Theme::button_selected` |
| open / add / recent flows | `slash::open_recent_workspace`, `App::{open_folder_or_workspace, add_root_checked}` | reused unchanged |
| session save / restore | `session::{start, snapshot, save_on_quit}` | extended (empty start) |
| window drive | `workspace_20261128-1133/qa-artifacts/signoff/xin.py`, FR-1 `smoke.sh` | copied into `qa-artifacts/T1/` |
| test app helpers | `welcome_tests::welcome_app`, slash_tests `use_sh` | mirrored in `empty_workspace_tests::empty_app` |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass | `session_tests::session_without_a_saved_one_starts_without_a_folder`, `a_corrupt_file_gives_one_notice_starts_without_a_folder_and_is_kept_as_bad`, `unsafe_session_files_are_ignored_with_one_notice`; `empty_workspace_tests::{an_empty_window_draws…, explorer_keys…, every_command…, every_slash_command…, the_startup_steps…}`; audit list above; window run title "vr-ide" (`window.result`) |
| AC-2 | pass | `empty_workspace_tests::the_add_workspace_button_and_its_key_open_the_command_line` (click at 3 sizes + shift+f1, input `/ws open ` cursor 9); `welcome_tests::welcome_without_a_folder_shows…`; `w2_ws_open.png` |
| AC-3 | pass | `empty_workspace_tests::{an_empty_window_opens_a_workspace_four_ways_without_a_question, a_terminal_without_a_folder_starts_in_the_home_folder, run_without_a_folder…, features_that_need_a_folder_say_so_once, new_entries_without_a_folder…, the_first_folder_fills…}`; `w4_workspace.png` |
| AC-4 | pass | `session_tests::a_window_without_a_folder_saves_none_and_restores_empty` (red by mutation), regression `session_restores_roots_tabs_explorer_and_terminal_layout`; window run roots `[]` then `[proj]` restored |
| BASE-1 | pass | diff = brief files + minimal ai/mod.rs guard + keymap default + their tests (file list above) |
| BASE-3 | pass | red seen: workspace compile red, empty_workspace_tests 5 failed, welcome key red; code-first tests proven by mutation (`qa-artifacts/T1/red/`) |
| BASE-4 | pass | trimmed outputs above, logs `qa-artifacts/T1/{test,guard,clippy-nodef,build,related}.log` |
| BASE-5 | pass | tests / guard / build via `run-heavy.sh`; window processes exited (exit=0 ×3) |
| BASE-6 | pass | code and notes English; comments say why |
| BASE-9 | pass | explorer ops refuse an empty root (`within`), so nothing is confined to the process cwd; no new input path |
| BASE-10 | pass | crate tests = profile guard map for crates/vr-ide/** and crates/vr-config/**; no workspace suite |
| BASE-11 | pass | no stash/checkout/restore; experiments undone by `cp` from copies |
| BASE-14 | pass | long runs as background tasks, turn ended, no polling |
| BASE-15 | pass | no process killed except the window script's own pids (watchdog `kill $G` of its own subshell) |
| BASE-16 | pass | Reuse table; capabilities.md line added |
| BASE-17 | pass | nothing installed; nothing in $TEAM_TOOLS |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created before first edit, progress lines above |
| BASE-22 | pass | `workspace.add_workspace` follows `workspace.*` names; test file `*_tests.rs` like neighbours |
| BASE-23 | pass | entry paths: window (`window_run.sh`), `--tui --session` (same `session::start`/`App`, tests on TestBackend), `vr-ide`/`vr-ide <dir>` unchanged (`cli::tests::cli_resolves_root`, `cli_opens_each_folder_as_a_root` green) |
| BASE-24 | pass | no git add/rm/commit |
| BASE-25 | pass | guard line exactly as profile, exit 0 (above) |
| BASE-32 | pass | D1 (empty start, saved restored), D2 (`/ws open `), D3 untouched (AI only guarded) |
| BASE-35 | pass | USER-3 no mockup; USER-4 only temp dirs in window run; USER-5 shift+f1 (F key, no alt, no ctrl+shift+letter, one key); USER-6 n-a beyond the above |
| BASE-38 | pass | rustfmt only on changed .rs files |
| BASE-45 | pass | AC-1..AC-4 texts in 01_spec.md |
| BASE-46 | pass | window run and tests on final code (debug build after last code change; only fmt of 2 test files after) |
| BASE-51 | pass | `qa-artifacts/T1/red/*` copies, `cp` back + `cmp` printed "restored" each time |
| COST-1 | pass | heavy via run-heavy |
| COST-3 | pass | no sleep loops (window script uses fixed sleeps for GUI settling only, no polling loop) |
| COST-5 | pass | window processes exited; nothing left running |
| COST-8 | pass | Edit tool + `perl -pi/-0pi` substitutions; no python heredoc edits (two perl `|`-delimiter slips undone from copies) |
| COST-9 | pass | no background task, server, watcher or window left running |
| COST-10 | pass | related set includes every test file naming changed APIs (signature follow-ups compiled and ran in the crate run) |
| COST-13 | pass | scripts in `qa-artifacts/T1/` |
| COST-15 | pass | 3 new snapshots written once, after final code |
| COST-16 | pass | full outputs in logs, trimmed here |

n-a: BASE-2 (no API contract) · BASE-7 (no commit) · BASE-8 (no dependency) · BASE-12, BASE-28, BASE-36 (this repo, own code only) · BASE-13 (no untracked file deleted) · BASE-20 (nothing removed; `Workspace::single` home fallback replaced, callers updated) · BASE-21 (no secrets in output) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-29, BASE-40, BASE-41 (no browser / outward writes / credentials) · BASE-31 (no containers) · BASE-33 (no external system state) · BASE-34 (nothing blocked) · BASE-37 (not a runtime-defect fix) · BASE-39 (no schema) · BASE-42 (no test settings changed) · BASE-43 (no access rules) · BASE-44 (no fake adapter) · BASE-47 (no computed value fix) · BASE-48 (no machine-state claim) · BASE-49 (no installed program probed) · BASE-50 (developer, not verifier) · COST-2, COST-4, COST-6, COST-7, COST-11, COST-12, COST-14, COST-17..COST-21 (qc/leader/web/CI/e2e/golden-image rules; no full suite, no audit, no e2e, no images merged)

Nothing left running.

DONE T1

## Round 1
Progress:
- read notes, review_T1.md, QC D-1; located app.rs start_index/drain_index, explorer.rs no_folder/below_root_of, find.rs project_needs_folder, ai/mod.rs:571
- tests added (red seen), fixes applied, related set green (240), empty-error mutation red->restored; guard + nodef clippy running in background
- guard + nodef clippy exit 0; notes written

### D-1 (QC): empty "go to file:" warning on every empty start
- Fix: `App::start_index` returns early when the workspace has no folder (no build, `index_rx` stays `None`); `App::drain_index` ignores an `IndexMsg::Error` with an empty text. `crates/vr-fs` untouched.
- Test: `empty_workspace_tests::an_empty_start_builds_no_index_and_shows_no_notice`. It calls `start_index` + go to file + drain → no index channel, no notice; an injected empty error → no notice.
  - red: `panicked at empty_workspace_tests.rs:488` (`index_rx` was Some), `qa-artifacts/T1/r1/red2.log`.
  - empty-error branch red by mutation (line removed): `["go to file: "]` FAILED, `r1/mut-empty-error.log`; restored with `cp` + `cmp` ("restored").
- Files: `crates/vr-ide/src/app.rs`.

### Review minor 1: one no-folder helper
- Fix: dead `App::root_or_notice` replaced by `App::needs_folder(&mut self, what) -> bool` (warns `"{what}: {NO_FOLDER}"` once and gives true without a folder). `commands/explorer.rs` `no_folder` and `commands/find.rs` `project_needs_folder` removed and their callers switched. `ai/mod.rs` `open_picker` only switched to `app.needs_folder("AI")`. Notice texts unchanged ("New", "New File", "New Folder", "Search in Project", "AI").
- Test: `empty_workspace_tests::needs_folder_says_so_once_only_without_a_folder` (exact text without a folder, silent with one).
  - red: compile `E0599 no method named needs_folder`, `r1/red1.log`.
  - existing `features_that_need_a_folder_say_so_once` and `new_entries_without_a_folder_say_so_and_create_nothing` still green.
- Files: `crates/vr-ide/src/app.rs`, `commands/explorer.rs`, `commands/find.rs`, `ai/mod.rs`.

### Review minor 2: explicit no-root guard for rename / move / trash
- Fix: `below_root_of` (used by `below_root` → move and trash, and by `rename_in`) now returns `Err(NO_FOLDER)` first when `app.explorer.roots` is empty.
- Test: `empty_workspace_tests::rename_move_and_trash_without_a_folder_refuse_with_the_no_folder_message`, using a real temp folder and a FakeTrash.
  - red: `left: Ok(Some(".../proj/b.txt")) right: Err("add a workspace folder first …")`. With zero roots, `rename_in` given an explicit root really renamed the file. This was a real gap, not only hardening.
  - green: the file stays, trash gives the no-folder notice, move leaves the file.
- Files: `crates/vr-ide/src/commands/explorer.rs`, `crates/vr-ide/src/empty_workspace_tests.rs`.

### Commands (trimmed real output)
- `run-heavy.sh env -u BROWSER cargo test -p vr-ide --lib -- empty_workspace_tests:: explorer_tests:: search_tests:: ai_tests:: welcome_tests:: workspace_tests:: workspace_ui_tests:: palette` -> `test result: ok. 240 passed; 0 failed` (`r1/related.log`)
- `run-heavy.sh cargo clippy -p vr-ide --all-targets --no-default-features -- -D warnings` -> `Finished … nodef exit 0` (`r1/clippy-nodef.log`)
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> no fmt diff, `Finished … guard exit 0` (`r1/guard.log`). The default-feature clippy of vr-ide is part of the workspace run.
- rustfmt only on the 5 changed .rs files.

### Changed compliance rows
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass | D-1 fixed: an empty start shows no stray notice (`an_empty_start_builds_no_index_and_shows_no_notice`) |
| AC-3 | pass | one helper for every "needs a folder" notice; rename / move / trash refuse explicitly without a folder |
| BASE-3 | pass | red seen for all 3 findings (compile red, 2 assertion reds, 1 mutation red) |
| BASE-9 | pass | explicit no-root guard in `below_root_of`; a caller-supplied root can no longer act with zero roots |
| BASE-16 | pass | duplicate no-folder checks merged into `App::needs_folder`; dead code removed |
| BASE-51 | pass | `r1/app.rs.orig`, restored + `cmp` "restored" |
| COST-9 | pass | the one background task (lint/guard) finished; nothing running |

Nothing left running.

DONE T1 (round 1)

## Round 2
Progress:
- read re-check major (first folder in an empty window never indexed); roots_changed in app_workspace.rs rebuilds only when file_index/index_rx is Some
- test added (red), fix applied, related set green (256), guard + nodef clippy exit 0

### Major (re-check round 1): the first folder in an empty window was never file-indexed
- Fix: new `App::index_wanted` flag. `start_index` sets it before its early return, so it is set even when there is no folder yet. `roots_changed` (`app_workspace.rs`) now rebuilds when `index_wanted || file_index.is_some() || index_rx.is_some()`.
  - Opening or adding the first folder (`/ws open`, `/ws add`, a recent row, Add workspace all reach `roots_changed`) builds the index as a normal start does.
  - An empty window still starts no build: `an_empty_start_builds_no_index_and_shows_no_notice` is still green.
- Test: `empty_workspace_tests::the_first_folder_in_an_empty_window_is_indexed`. Steps: empty app, `start_index()`, then `add_root_checked(proj)`. Expected: an index build has started, and after draining `file_index` is Some with no "go to file" notice.
  - red: `panicked at empty_workspace_tests.rs:569: the first folder starts an index build` (`qa-artifacts/T1/r1/r2-red.log`).
  - green: in the related run.
- Files: `crates/vr-ide/src/app.rs`, `crates/vr-ide/src/app_workspace.rs`, `crates/vr-ide/src/empty_workspace_tests.rs`.

### Commands (trimmed real output)
- `run-heavy.sh env -u BROWSER cargo test -p vr-ide --lib -- empty_workspace_tests:: explorer_tests:: search_tests:: welcome_tests:: workspace_tests:: workspace_ui_tests:: palette session_tests:: app_tests::` -> `test result: ok. 256 passed; 0 failed` (`r1/r2-related.log`)
- `run-heavy.sh cargo clippy -p vr-ide --all-targets --no-default-features -- -D warnings` -> `nodef exit 0` (`r1/r2-clippy-nodef.log`)
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> no fmt diff, `guard exit 0` (`r1/r2-guard.log`)
- rustfmt only on the 3 changed .rs files.

### Changed compliance rows
| Rule | Status | Evidence |
|---|---|---|
| AC-3 | pass | the first folder from an empty window is indexed (`the_first_folder_in_an_empty_window_is_indexed`) |
| BASE-3 | pass | red seen (`r2-red.log`) before the fix |
| COST-9 | pass | the one background task (lint/guard) finished; nothing running |

Nothing left running.

DONE T1 (round 2)
