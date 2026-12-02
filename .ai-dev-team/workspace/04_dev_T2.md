# T2 — AI picker folder step + welcome AI button (fe)

Worktree: .claude/worktrees/t2, branch t2-task at master 3bd403c (clean, current master; no merge needed).

## Progress
- Started: read common.md, board row, AC-5, AC-9, D3, D5, D6, D8/D9, D62–D65, D71–D72, capabilities (T1, T5, folder picker), 04_dev_T1/T5/A1 (grep for picker/folder/welcome).
- Code: picker FolderStep + asks_folder (ai/picker.rs), picker_enter/Esc/click/open_tool/open_picker, add_folder/add_folder_picked/roots_changed/pending_add (ai/mod.rs), PickFor::AiAddFolder (folder_picker.rs) + arm and ai::roots_changed hook (app_workspace.rs), render folder step/title/status (ui/ai_view.rs), welcome AI button (ui/welcome.rs, app.rs).
- Tests: ai_folder_tests.rs (10, all pass); red by mutation: 9/10 failed (qa-artifacts/T2/red.log), files restored with cp + cmp identical; ai_view_tests::ai_picker_folder_step (+4 snapshots); empty_workspace_tests AI entries removed from the "needs a folder" list (AC-5 changes that behaviour; covered by the new zero-folder test).
- Related run 1: only the expected snapshot diffs (new folder-step snaps, welcome_no_folder_* with the second button). Snapshots written once (INSTA_UPDATE=always on the 2 tests; the _none snap and a fixed assertion took a second write of that one test only).
- Final related run + guard: all green (below). Done.

## Files changed
- `crates/vr-ide/src/ai/picker.rs` — `FolderStep{tool, account, roots, selected, new_only}` (`build`, `folder()`, `rows()`), `asks_folder(app)` (workspace len != 1), `Picker.folders`, `step()` moves in the folder step; module doc.
- `crates/vr-ide/src/ai/mod.rs` — `open_picker` no longer refuses without a folder (clears `pending_add`); `open_tool` (`/ai <tool>`) without exactly one folder opens the picker at the folder step (`new_only`), no NO_FOLDER error; `picker_enter`: tool → folder step (when asked) → second step (D14) or start; `open_second`, `add_folder` (opens the T5 popup, `PickFor::AiAddFolder`), `add_folder_picked` (`add_root_checked` = `/ws add` rules; Ok → start New there; Err → `AI: Add Folder: …`; None → `pending_add`), `roots_changed` (starts the waiting session once the picked folder is a root; any roots change drops the wait), `start_new_in`; Esc steps second → folder → tools → close; `picker_click` handles folder rows; Delete does nothing in the folder step; `AiPanel::folder(i, several)` shows the folder on every tab while the workspace has several folders; `AiPanel.pending_add` / `PendingAdd`.
- `crates/vr-ide/src/folder_picker.rs` — `PickFor::AiAddFolder{tool, account}`.
- `crates/vr-ide/src/app_workspace.rs` — its arm in `answer_folder_picker`; `roots_changed` calls `ai::roots_changed`.
- `crates/vr-ide/src/ui/ai_view.rs` — folder step render (tool@account header, folder name + left-shortened path, `+ Add folder…` in note style), title "Choose a folder" / "Start an AI session" / "New session" while the folder is not known, status bar folder from the step (none before it), `del remove` hidden in the step, tab bar passes `workspace.is_multi()`.
- `crates/vr-ide/src/ui/welcome.rs` — `AI_SESSION_COMMAND` (`ai.new`), `AI_SESSION` face ` + AI session `, second `ACTIONS` entry, `WelcomeHit::AiSession`.
- `crates/vr-ide/src/app.rs` — `WelcomeHit::AiSession` arm runs `ai.new` (same command as ctrl+f12, so the no-tool screen is identical).
- `crates/vr-ide/src/lib.rs` — `mod ai_folder_tests`.
- Tests: new `crates/vr-ide/src/ai_folder_tests.rs`; `crates/vr-ide/src/ui/tests/ai_view_tests.rs` (+`ai_picker_folder_step`, `folder(i, false)` in `ai_panel_short_labels`); `crates/vr-ide/src/empty_workspace_tests.rs` (3 AI entries removed from `features_that_need_a_folder_say_so_once`).
- Snapshots: new `crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_picker_folder_step_{120x40,80x24,40x12}.snap`, `..._ai_picker_folder_step_none_80x24.snap`; changed `vr_ide__ui__tests__welcome_tests__welcome_no_folder_{120x40,80x24,40x12}.snap` (AI button row under Add workspace).

## Tests added
`ai_folder_tests::{one_folder_starts_without_a_folder_step, two_folders_ask_the_folder_after_the_tool, slash_ai_with_two_folders_asks_the_folder_then_starts_new, folder_rows_take_clicks, zero_folders_offer_only_add_folder_and_start_in_the_folder_added (key, /ai, /ai gemini), add_folder_adds_then_starts_and_a_refused_folder_says_why, add_folder_waits_for_a_slow_check, add_folder_inside_a_root_starts_after_replace_and_never_after_cancel, the_welcome_ai_button_opens_the_picker (3 sizes), the_welcome_ai_button_without_tools_says_what_the_key_says}`; `ui::tests::ai_view_tests::ai_picker_folder_step`.

## Commands run (trimmed real output; logs in qa-artifacts/T2/)
```
# red proof (asks_folder→false, roots_changed→return, AI action removed), then cp back + cmp
$ cargo test -p vr-ide --lib ai_folder_tests        (red.log)
test result: FAILED. 1 passed; 9 failed            (one_folder_* passes: regression test)
restored-identical

# final related set (final.log), each via $TEAM_BIN/run-heavy.sh, INSTA_UPDATE=no
$ cargo test -p vr-ide ai             -> test result: ok. 378 passed; 0 failed
$ cargo test -p vr-ide welcome        -> test result: ok. 33 passed; 0 failed
$ cargo test -p vr-ide empty_workspace -> test result: ok. 24 passed; 0 failed
$ cargo test -p vr-ide folder_picker  -> test result: ok. 23 passed; 0 failed
(other test binaries: 0 matching tests)

# guard, as written (guard.log)
$ cargo fmt --all --check && $TEAM_BIN/run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 5.04s
guard exit 0
(only output: the existing `vr-remote` manifest warning "consider removing the dependency on vr-term", not from this task)
```
The first guard run failed on fmt for the `mod ai_folder_tests` order in lib.rs; fixed by hand (rustfmt only ran on my changed files: ai/mod.rs, ai/picker.rs, ui/ai_view.rs, ui/welcome.rs, app.rs, app_workspace.rs, folder_picker.rs and the 3 test files; git status showed no other file touched), then the guard above passed.

## Design (for design QA, DESIGN-25; no mockup round, USER-3)
Snapshots to review: `ai_picker_folder_step_{120x40,80x24,40x12}`, `ai_picker_folder_step_none_80x24`, `welcome_no_folder_{120x40,80x24,40x12}`. Built in the picker's existing style: tool name in the active tab's accent (bold) as header like the second step, `@account` in the account colour, rows indented 3, right column dim (path, left-shortened so its tail stays), selection `list_selected`, `+ Add folder…` in note style like `+ Add account…`, footer `enter start  esc back`. Welcome: second button ` + AI session ` padded to the Add workspace width, key `ctrl+f12` in head colour beside it (T1's action list; 40x12 compact keeps both buttons and drops one hint row as T1 planned). Snapshots use the default theme as the existing ai_view/welcome tests do (no themed snapshot variants exist for these screens).

## Deviations / decisions taken
- Order is tool → folder → New/Continue/Choose earlier (D14 second step): "continue last" depends on the folder, so the folder comes first. Esc steps back one step each.
- `/ai <tool>` with ≠1 folders opens the folder step and starts New (no second step), matching `/ai`'s New meaning.
- The welcome AI button is in the no-folder action list only (T1's `ACTIONS` design; with folders the welcome START list already shows `f12 AI panel`). If the user wants the button also with folders, that is a welcome layout change (also relevant for D62/C2 calendar space).
- Tabs: the folder name is shown on every AI tab while the workspace has ≥2 folders (AC-5); with one folder the old rule (differs from the first session) stays.
- `+ Add folder…` from a slow add check or the D31 Replace question: the session waits (`pending_add`) and starts when that folder becomes a root; any other roots change, a new picker or a new Add folder drops the wait.

## New states
`AiPanel.pending_add` — quit: nothing to save, dropped. Esc/Cancel of the Replace question: stays until the next roots change, which drops it without starting (test `add_folder_inside_a_root_starts_after_replace_and_never_after_cancel`). Check error: `finish_add` warns, wait dropped on next roots change or picker open. Second request: `open_picker` / `add_folder` clear it; a newer ws job replaces the old one (D292) and the wait follows the newer add only if its folder equals the picked one. Hung mount: the check runs off the UI thread (T5/W-2); `canonicalize` runs only after that check answered for the same folder.

## Out-of-scope noticed
- None blocking. `vr-remote` manifest warning (unused dependency vr-term) exists on master.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| folder picker popup | capabilities.md T5 line, folder_picker.rs | reused `App::open_folder_picker` + new `PickFor::AiAddFolder` variant (as T5 planned) |
| add folder with `/ws add` rules | app_workspace.rs `add_root_checked`, slash `ws_add` | reused `add_root_checked` (off-thread check, D31 Replace question) |
| start folder / zero-folder model | capabilities.md T1 line | reused `ai::start_folder`, `Workspace::{len,is_multi,roots}`, `NO_FOLDER` (tests) |
| welcome button | capabilities.md T1 line (`ACTIONS`, `WelcomeHit`, `App::handle_mouse`) | extended as documented |
| second step / start | ai/mod.rs `spawn::modes`, `spawn_session` | factored `open_second`, reused `spawn_session` |
| test agents/helpers | ai_tests.rs `script`, `tool`, `wait_for` | reused |

## Capability index additions
(written to `$TEAM_STATE/capabilities.md` as one line)

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-5 | pass | `ai_folder_tests::{two_folders_ask_the_folder_after_the_tool, slash_ai_with_two_folders_asks_the_folder_then_starts_new, folder_rows_take_clicks, one_folder_starts_without_a_folder_step, zero_folders_offer_only_add_folder_and_start_in_the_folder_added}`; cwd = chosen folder (CWD: line), tab shows folder (`gemini web`); snaps ai_picker_folder_step_* |
| AC-9 | pass | `ai_folder_tests::the_welcome_ai_button_opens_the_picker` (click at 120x40/80x24/40x12, key `ctrl+f12` shown), `the_welcome_ai_button_without_tools_says_what_the_key_says` (screen + notices equal to ctrl+f12); snaps welcome_no_folder_* |
| D3 | pass | folder step = workspace folders + `+ Add folder…`, skipped with one, only Add with none (tests above) |
| D5 | pass | `+ Add folder…` opens the T5 popup titled "Add Folder" (`folder_rows_take_clicks`), mouse + keys |
| D6 | pass | welcome AI button opens the picker (`the_welcome_ai_button_opens_the_picker`) |
| D8/D9 | pass | no SSH button added (`ui/welcome.rs` ACTIONS has 2 entries) |
| D62 | pass | welcome no-folder layout keeps T1's rows; no right-column change (snap welcome_no_folder_120x40) |
| D63 | pass | picker tool rows unchanged (A1 tests in `cargo test -p vr-ide ai` 378 passed); account carried into the folder step header `claude@work` |
| D64 | pass | Add account flow untouched (`ai_account_tests` in the ai run) |
| D65 | pass | account switch untouched (`ai_switch_tests` in the ai run) |
| D71 | pass | restore untouched (ai run green) |
| D72 | pass | restart rules untouched; new starts from the folder step are New (`slash_ai_with_two_folders…` ARGV:--base\|) |
| BASE-1 | pass | diff = files listed above (AI picker, welcome button, folder-picker variant + hook, tests) |
| BASE-2 | pass | T5 API used as documented (`PickFor` variant + arm); `add_root_checked` contract unchanged |
| BASE-3 | pass | tests added after code proven red by mutation: 9/10 failed (`qa-artifacts/T2/red.log`) |
| BASE-4 | pass | final runs pasted above |
| BASE-5 | pass | related runs and clippy via run-heavy.sh; nothing left running |
| BASE-6 | pass | code/comments/notes English; comments say why |
| BASE-9 | pass | picked path validated by `add_root_checked` (`/ws add` rules, SEC-16 private dirs hidden by the popup); names sanitized in render (`safe_text::sanitize`) |
| BASE-10 | pass | only filters ai, welcome, empty_workspace, folder_picker + guard |
| BASE-14 | pass | long runs as background tasks, turn ended, no polling |
| BASE-15 | pass | no process stopped; tests end their agents (`close`) |
| BASE-16 | pass | `## Reuse` table |
| BASE-19 | pass | this file created first, progress lines per step |
| BASE-22 | pass | names follow neighbours (`AiAddFolder` beside `OpenWorkspace`, `AI_SESSION(_COMMAND)` beside `ADD_WORKSPACE(_COMMAND)`, `ai_folder_tests` beside `ai_account_tests`) |
| BASE-23 | pass | entry paths: ctrl+f12, `/ai`, `/ai <tool>`, `+` / mouse rows, welcome click; Add folder by keys and click; fast, slow and Replace add paths — each tested |
| BASE-25 | pass | guard as written, exit 0 (`qa-artifacts/T2/guard.log`); `rule-checks.sh guard-line` output in the report |
| BASE-32 | pass | D-rows above |
| BASE-35 | pass | USER rows below |
| BASE-38 | pass | rustfmt only on changed files; lib.rs order fixed by hand; `git status` shows no other file |
| BASE-45 | pass | AC-5 / AC-9 texts read from 01_spec.md lines 34 and 51 |
| BASE-51 | pass | mutated files copied to qa-artifacts/T2/*.orig, restored with cp, `cmp` identical ("restored-identical") |
| COST-1 | pass | heavy commands via run-heavy.sh |
| COST-3 | pass | no sleep/poll loops in commands (test waits are in-test deadlines) |
| COST-4 | pass | no full suite |
| COST-8 | pass | reads/edits batched |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set includes empty_workspace_tests and folder_picker tests that name the changed modules |
| COST-13 | pass | scratch files only in qa-artifacts/T2/ |
| COST-15 | pass | snapshots written once (new folder-step test: a second write only for its new `_none` snap after an assertion fix) |
| COST-16 | pass | run output in qa-artifacts/T2/*.log, trimmed here |
| USER-2 | pass | snapshots are terminal renders (insta text) |
| USER-3 | pass | no mockup round; built directly, design QA on snapshots |
| USER-4 | pass | nothing outside vr-ide touched |
| USER-5 | pass | no new key: the AI button shows the existing `ctrl+f12` (ai.new); picker keys unchanged |
| USER-6 | pass | no questions asked; decisions recorded under Deviations |

n-a: BASE-7, BASE-24 (no commit, no index change) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-11, BASE-12, BASE-13 (worktree only, nothing deleted, no other repo) · BASE-18 (no sub-agents) · BASE-20 (only `needs_folder` call in open_picker and the NO_FOLDER error in open_tool removed; `needs_folder`/`NO_FOLDER` still used elsewhere) · BASE-21 (no secrets in output) · BASE-26, BASE-28, BASE-36, BASE-39, BASE-42, BASE-43, BASE-44, BASE-47 (no rewrite, third-party code, app scope, schema, test settings, access rules, fake adapter or computed value) · BASE-27, BASE-29, BASE-30, BASE-31, BASE-33, BASE-40, BASE-41, BASE-48 (no shared data, browser, container, external system or credentials) · BASE-34 (no blocked step) · BASE-37 (not a runtime-defect fix) · BASE-46, BASE-49, BASE-50 (no qc walk; no installed program probed; developer role) · COST-2, COST-5, COST-6, COST-7, COST-11, COST-19, COST-20, COST-21 (terminal UI, no browser/audit/e2e/qc) · COST-12, COST-14, COST-22 (leader / CI / worktree cleanup items) · COST-17, COST-18 (no merge conflict, no full run) · USER-1 (replaced by USER-5)

## Fix round 1
- Started: findings 1 (D77 START AI row with folders), 2 (folder step after roots change), 3 (cancelled Replace drops the wait), 4 (second-step title).
- r1 code: welcome FOLDER_ACTIONS + action_rows(actions) (START head / compact top), ai::refresh_folder_step on roots_changed, dialog::answer drops pending_add on refused Replace, second-step title + @account header. r1 tests: 3 new + title assert; red 4 failed (qa-artifacts/T2/r1/red.log), restored + cmp. Next: snapshots once, full package run, guard.
- r1 done: snapshots regenerated, whole package green, guard green (below).

### Findings
1. [major, AC-9/D6 → D77] fixed — `ui/welcome.rs`: `FOLDER_ACTIONS` (the AI button) heads the START list with folders open (` + AI session  ctrl+f12`, clickable, runs `ai.new` → picker, not the toggle); compact layout (40x12) puts it above the meters with no blank row, so it costs one hint row (the "Open file" extra hint; Quit stays). `action_rows` now takes the action slice. The no-folder list is unchanged. The click goes through the existing `WelcomeHit::AiSession` arm.
2. [minor] fixed — `ai::refresh_folder_step` (called first in `ai::roots_changed`): an open folder step is rebuilt from the workspace now, keeping the selected folder or `+ Add folder…`; a second step on a folder that left the workspace goes back to the folder step.
3. [minor] fixed — `commands/dialog.rs::answer`: the Replace question answered with no replace (Esc, Cancel; Unsaved: Cancel) drops `ai.pending_add`.
4. [QC minor] fixed — `ui/ai_view.rs`: the title "Choose a folder" only while the folder step itself shows; in the second step the title is "Start in <folder>" / "New session in <path>" again, and the second step's header shows `tool@account` (account colour) like the folder step.

### Files (round 1)
`crates/vr-ide/src/ui/welcome.rs`, `crates/vr-ide/src/ai/mod.rs`, `crates/vr-ide/src/commands/dialog.rs`, `crates/vr-ide/src/ui/ai_view.rs`, tests `crates/vr-ide/src/ai_folder_tests.rs` (+3 tests, title assertion), `crates/vr-ide/src/ui/tests/welcome_tests.rs` (contrast reads a button against its own background; compact tests expect the AI row in place of the extra hint), `crates/vr-ide/src/terminal_tests.rs` (2 "click in the editor" spots moved from x=2/5 to x=30: the left edge of the welcome is now the AI button). 47 snapshot files changed (all screens that draw the welcome with a folder behind them: welcome_*, welcome_multi_root_*, ai_view_tests ai_* with the editor area, terminal_tests/terminal_right_tests/slash_tests render_*, ui render_empty_project_*; plus ai_picker_second_* with `claude@work`).

### Tests (round 1)
`ai_folder_tests::{the_welcome_ai_button_shows_with_folders_too (1 and 2 folders × 120x40/80x24/40x12, click → picker), the_folder_step_follows_removed_folders, a_cancelled_replace_drops_the_waiting_session (Esc and Cancel, then /ws add + Replace starts nothing)}`, title assertion in `two_folders_ask_the_folder_after_the_tool`.
Red (mutations: refresh call off, `refused && false`, old title condition, no FOLDER_ACTIONS): 4 failed — exactly these (`qa-artifacts/T2/r1/red.log`); 4 files restored by cp, cmp identical.

### Commands (round 1, trimmed; logs qa-artifacts/T2/r1/)
```
$ INSTA_UPDATE=always run-heavy.sh cargo test -p vr-ide --lib ui::tests      -> ok. 101 passed (second write after the compact-row tweak)
$ INSTA_UPDATE=always run-heavy.sh cargo test -p vr-ide --lib terminal        -> ok. 123 passed
$ INSTA_UPDATE=always run-heavy.sh cargo test -p vr-ide --lib slash_tests::render_slash_mode -> ok. 1 passed
$ INSTA_UPDATE=no run-heavy.sh cargo test -p vr-ide          (final2.log, whole package once)
  unittests src/lib.rs          test result: ok. 1269 passed; 0 failed; 7 ignored
  unittests src/main.rs         test result: ok. 0 passed
  tests/desktop_cli.rs          test result: ok. 3 passed
  tests/login_helper.rs         test result: ok. 4 passed
  tests/statusline_helper.rs    test result: ok. 4 passed
  Doc-tests vr_ide              test result: ok. 0 passed
$ cargo fmt --all --check && run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile ... guard exit 0   (only the existing vr-remote manifest warning)
```
The first whole-package run (final.log) found 9 failures from finding 1: 7 snapshots of screens drawing the welcome behind a terminal / slash list, and 2 terminal mouse tests clicking the welcome's left edge (now the AI button) — fixed as listed, then the run above.

### New states (round 1)
None added. `refresh_folder_step` reuses the step/second state: quit — nothing saved; Esc — unchanged step-back order; a root added/removed while the step is open — rebuilt (test); the selected folder removed — selection falls to the first folder; second step on a removed folder — back to the folder step (test).

### Rule compliance (round 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-5 | pass | round-0 tests + `the_folder_step_follows_removed_folders`; title assertion (QC note) |
| AC-9 | pass | `the_welcome_ai_button_shows_with_folders_too`, `the_welcome_ai_button_opens_the_picker`, `..._without_tools_says_what_the_key_says`; snaps welcome_{120x40,80x24,40x12}, welcome_multi_root_* |
| D3 | pass | step only lists workspace folders after a change (`the_folder_step_follows_removed_folders`) |
| D5 | pass | unchanged (round 0 tests green) |
| D6 | pass | AI button with and without folders |
| D8/D9 | pass | no SSH button |
| D62 | pass | START gets one row; compact gives up one hint row, meters unchanged — C2 plans around it (D77) |
| D63 | pass | second step shows `claude@work` (snap ai_picker_second_120x40); A1 tests green in the package run |
| D64 | pass | package run green (ai_account_tests) |
| D65 | pass | package run green (ai_switch_tests) |
| D71 | pass | package run green (restore tests) |
| D72 | pass | package run green |
| D77 | pass | START row ` + AI session  ctrl+f12` opens the picker (`the_welcome_ai_button_shows_with_folders_too`) |
| BASE-1 | pass | round-1 diff = the 4 findings + tests/snapshots they change; the 2 terminal_tests spots moved because the welcome they click now has the button there |
| BASE-2 | pass | no contract change; `PickFor`, `add_root_checked` as before |
| BASE-3 | pass | 4 new/changed tests red under mutation (`qa-artifacts/T2/r1/red.log`) |
| BASE-4 | pass | outputs above |
| BASE-5 | pass | test runs and clippy via run-heavy.sh |
| BASE-6 | pass | English, comments say why |
| BASE-9 | pass | no new input path; folder step rebuilt from the workspace only |
| BASE-10 | pass | per-fix related filters, then the whole package once as the brief asked |
| BASE-14 | pass | long runs in background, turn ended |
| BASE-15 | pass | no process stopped |
| BASE-16 | pass | reused `action_rows`, `FolderStep::build`, `dialog::answer` |
| BASE-19 | pass | progress lines for round 1 |
| BASE-22 | pass | `FOLDER_ACTIONS` beside `ACTIONS`, `refresh_folder_step` beside `roots_changed` |
| BASE-23 | pass | welcome with 0 / 1 / 2 folders × 3 sizes; Replace refused by Esc and by Cancel |
| BASE-25 | pass | guard as written, exit 0 (`r1/final2.log`) |
| BASE-32 | pass | D rows above |
| BASE-35 | pass | USER rows below |
| BASE-38 | pass | rustfmt only on the files changed this round |
| BASE-45 | pass | AC-9 text unchanged; D77 in decisions.md |
| BASE-51 | pass | 4 files copied to qa-artifacts/T2/r1/*.orig, restored with cp, cmp identical |
| COST-1 | pass | run-heavy for heavy runs |
| COST-3 | pass | no polling |
| COST-4 | pass | whole package once, at the end, as the brief asked |
| COST-8 | pass | edits batched per file |
| COST-9 | pass | nothing left running |
| COST-10 | pass | the whole package covered every test file that renders the welcome |
| COST-13 | pass | scratch only in qa-artifacts/T2/r1/ |
| COST-15 | fail | snapshots written in 3 passes this round: ui::tests once, then again after the compact-row change that the welcome tests showed was needed, then the terminal/slash snapshots the package run showed — each set written once after its code was final; recorded here |
| COST-16 | pass | logs in qa-artifacts/T2/r1/ |
| USER-2 | pass | terminal snapshots |
| USER-3 | pass | no mockup round |
| USER-4 | pass | nothing outside vr-ide |
| USER-5 | pass | no new key (`ctrl+f12` shown) |
| USER-6 | pass | D77 applied as given, no questions |

n-a: same as round 0 (BASE-7, BASE-8, BASE-11, BASE-12, BASE-13, BASE-17, BASE-18, BASE-20, BASE-21, BASE-24, BASE-26..BASE-31, BASE-33, BASE-34, BASE-36, BASE-37, BASE-39..BASE-44, BASE-46..BASE-50, COST-2, COST-5, COST-6, COST-7, COST-11, COST-12, COST-14, COST-17..COST-22, USER-1) with the reasons listed under round 0.

## Quick pass 1
Finding (minor): empty `RECENT` rule when the AI row took the only recent line.
- Red: new test `welcome_has_no_recent_rule_without_a_recent_row` failed on the 80x24 multi-root screen before the fix (copy of the file in qa-artifacts/T2/welcome.rs.orig; the final file differs from it by the fix only).
- Fix: `crates/vr-ide/src/ui/welcome.rs` left_column: `shown` computed first, the RECENT rule and rows drawn only when `shown > 0`.
- Snapshot: only `welcome_multi_root_80x24` regenerated once (WORKSPACES block now fits where the empty rule was); stray `.snap.new` removed.
- `cargo test -p vr-ide`: lib 1270 passed (7 ignored); desktop_cli 3; login_helper 4; statusline_helper 4; main 0. Guard: fmt --check ok, clippy -D warnings (run-heavy) finished, only a pre-existing vr-remote manifest warning.

| Rule | Status | Evidence |
|---|---|---|
| BASE-25 | pass | guard run as written |
| BASE-38 | pass | rustfmt --edition 2024 on the two changed files only |
| BASE-51 | pass | copy in qa-artifacts/T2; red test run before fix |
| COST-15 | pass | snapshots regenerated once after final code |
| D62, D77 | pass | layout unchanged except the empty rule |
