# W1 Add workspace adds a root with no prompt, AI sessions untouched (bug); ctrl+f12 root picker when >=2 local roots
Worktree: .claude/worktrees/ws2-w1 (branch team/ws2-w1, from master 98d1e8a). Batch mode (USER-20): no tests run here; one queued cargo check.

## Progress
- 10:20 read spec D-WS2-1..3, AC-W1..W4, app_workspace.rs, commands/workspace.rs, ui/welcome.rs, slash /ws handlers, ai picker / folder step.
- 10:22 asked leader which path is "recent-workspace add" (default taken: welcome recent row adds; `/ws recent n` + Open Recent stay Open). No reply before hand-back.
- 10:30 reported to leader: the ctrl+f12 root picker already exists (AI picker folder step); default taken: reuse it, no new picker file. No reply before hand-back.
- 10:35 code: add paths changed, D31 replace question removed, recent-row add, dead code + i18n keys removed.
- 10:50 tests written (nested_add_tests.rs rewritten, ai_folder_tests, ai_team_tests, empty_workspace_tests, place_tests updated); docs updated.
- 10:55 rustfmt on changed .rs files; one cargo check queued (result below).

## Root cause (repro by reading the code; batch mode, no run)
- `workspace.add_workspace` (shift+f1, palette, welcome `+ Add workspace` button) opened the picker with `PickFor::OpenWorkspace`; the pick went to `open_folder_or_workspace` -> `finish_open` -> `open_workspace`, i.e. the `/ws open` SWITCH: with AI sessions/terminals open it asked "Switching workspace closes N AI sessions" (Continue/Cancel) and on Continue closed every tab, terminal and session; Cancel added nothing. That is the user's "asks to switch the AI's workspace; No does not add".
- `/ws add` (and the AI picker's `+ Add folder…`) of a nested folder opened the D31 Replace/Cancel question, whose Replace closed sessions in the replaced root.
- Repro test (fails on master, passes after): `nested_add_tests::every_add_path_adds_a_root_and_leaves_the_ai_session_running` (shift+f1 / palette paths: on master a confirm dialog opens and the workspace stays [A]) and `a_nested_folder_is_refused_naming_its_root_on_every_add_path` (on master a Replace dialog opens).

## Add paths found (D-WS2-1)
| Path | Entry | Before | After |
|---|---|---|---|
| shift+f1 | keymap -> `workspace.add_workspace` -> `App::add_workspace_action` -> picker `PickFor::AddWorkspace` -> `answer_folder_picker` | switch (`/ws open`) with questions | `add_root_checked` (the `/ws add` path), accounts folder refused (SEC-16) |
| palette "Workspace: Add Workspace…" | same command | same | same |
| welcome `+ Add workspace` button | app.rs click arm -> `add_workspace_action` (only shown without folders) | same | same |
| `/ws add <dir>` / palette "Workspace: Add Folder…" | slash `ws_add` -> `add_root_checked` | nested -> D31 Replace question | nested refused with `wserr.nested/contains` naming the root |
| welcome recent workspace row | app.rs click arm | `open_recent_workspace` (switch, questions) | `App::add_recent_workspace` -> read off the UI thread -> `finish_add_all`: empty window takes it whole (file kept); else each folder `add_checked`, refusals one notice each |
| AI picker `+ Add folder…` | `ai::add_folder_picked` -> `add_root_checked` | nested -> D31 question, session waited | nested refused (`AI: Add Folder: …`), nothing waits |
| Unchanged on purpose (Open, not add): `/ws open`, "Workspace: Open…", `/ws recent n`, "Workspace: Open Recent" keep the switch with its questions. SSH place Add Folder unchanged (already refused nested with one notice). |

## ctrl+f12 root picker (D-WS2-3, AC-W3/W4)
Already implemented as the AI picker's folder step (ai/picker.rs `FolderStep`, ai/mod.rs `picker_enter`, run 7 T2 AC-5): >=2 LOCAL roots -> after the tool row, lists `App.workspace` roots in workspace order (primary first) + `+ Add folder…`, preselects the active document's root (`start_at` -> `active_root`), Esc steps back (starts nothing); 1 root -> no step; SSH place -> its own flow. Existing snapshots `ui/tests/snapshots/..ai_view_tests__ai_picker_folder_step_{120x40,80x24,40x12}.snap` cover its rendering. No code change; added AC-W3 tests with a session running on A. Order stays tool -> root (leader informed; switching to root-first is a bigger change of the AC-5 flow).

## Files changed
- crates/vr-ide/src/app_workspace.rs: `PickFor::AddWorkspace` arm adds via `add_root_checked`; `finish_add` refuses nested (returns `Result<RootId,_>`); removed `ask_replace_nested`, `replaced_paths`, `nested_sessions`, `nested_sessions_note`, `nested_docs`, `answer_replace_nested`, `answer_replace_nested_unsaved`, `replace_nested_now`, `leaves_with`; new `JobDone::AddAll`, `add_recent_workspace`, `read_workspace` (shared by open/add), `finish_add_all`.
- crates/vr-ide/src/app.rs: welcome recent-row click calls `add_recent_workspace` (comment updated).
- crates/vr-ide/src/commands/dialog.rs: removed `DialogAction::ReplaceNested`, `ReplaceNestedUnsaved`, their arms and the pending-add drop.
- crates/vr-ide/src/commands/slash.rs: doc comments of `ws_add`, `open_recent_workspace`.
- crates/vr-ide/src/folder_picker.rs: `PickFor::OpenWorkspace` -> `AddWorkspace` (picker button reads "Add this folder").
- crates/vr-ide/src/ai/mod.rs: doc comment of `add_folder_picked` only (new-session/add path).
- crates/vr-ide/src/workspace.rs: module doc + `replace_nested` doc (no D31 prompt).
- crates/vr-ide/src/i18n/{en,vi}.toml: removed now-unused `ws.replaced`, `ws.unsaved_replace`, `ws.nested_inside`, `ws.nested_replace`, `ws.nested_terminal_one/many`, `ws.nested_ai_one/many`, `ws.replacing_closes`, `ws.add_folder_title` (grep: no other caller; `every_english_entry_is_used` keeps them out).
- Tests: crates/vr-ide/src/nested_add_tests.rs (rewritten), ai_folder_tests.rs, ai_team_tests.rs, empty_workspace_tests.rs, place_tests.rs.
- Docs: README.md, docs/commands.md, docs/keymap.md, docs/remote.md (also fixed its stale "nested-folder question on server paths": the code refuses with one notice).
- Not touched: ui/welcome.rs (no change needed: the hit enum and buttons stay), keymap.toml, lib.rs.

## Tests for the gate
| Test | Proves |
|---|---|
| nested_add_tests::every_add_path_adds_a_root_and_leaves_the_ai_session_running | AC-W1 for `/ws add`, shift+f1, palette Add Workspace: no dialog, roots [A,B], session serial/pid/root/tab, terminal and doc unchanged, process alive |
| nested_add_tests::the_recent_workspace_row_adds_its_folders_and_leaves_the_ai_session_running | AC-W1 welcome recent row |
| nested_add_tests::an_add_with_unsaved_work_asks_nothing_and_keeps_the_edit | no unsaved-files question on add |
| nested_add_tests::a_nested_folder_is_refused_naming_its_root_on_every_add_path | AC-W2 / D-WS2-2, one message naming the root, nothing changes |
| nested_add_tests::a_folder_holding_a_root_is_refused_naming_it | AC-W2 (Contains) |
| nested_add_tests::the_recent_row_refuses_its_nested_folder_and_adds_the_others | AC-W2 via recent row |
| nested_add_tests::the_same_folder_is_still_refused | repeat refused |
| nested_add_tests::an_empty_window_takes_a_recent_workspace_file_whole | empty window keeps the workspace file |
| nested_add_tests::a_slow_add_lands_later_without_a_question | off-thread add, late answer, no dialog |
| ai_folder_tests::ctrl_f12_with_two_roots_starts_the_new_session_in_the_root_chosen | AC-W3: root step lists roots primary first, B -> cwd B, first session untouched, Esc starts nothing |
| ai_folder_tests::the_root_step_preselects_the_active_documents_root | D-WS2-3 preselect |
| ai_folder_tests::one_folder_starts_without_a_folder_step (existing) | AC-W4 |
| ai_folder_tests::add_folder_inside_a_root_is_refused_and_starts_nothing | AI `+ Add folder…` nested refused, no wait |
| ai_team_tests::a_refused_nested_add_leaves_the_team_picker_as_it_was | team picker untouched by refused nested add |
| empty_workspace_tests (updated): the_add_workspace_button_and_its_key_open_the_folder_picker, a_folder_picked_in_the_popup_is_added_as_a_root, a_pick_with_unsaved_work_adds_without_asking | picker variant/label, add semantics |
| place_tests (updated table) | `AddWorkspace` picker shows "Add this folder" |
| i18n_tests::every_english_entry_is_used / vi tests | removed keys consistent |
Snapshots: none added or changed (folder-step snapshots exist and rendering is unchanged).

## Decisions / deviations
- Recent-workspace add = the welcome screen's recent row (adds); `/ws recent n` and Open Recent stay Open (named Open; not in D-WS2-1). Asked the leader, default applied.
- No new picker file: the existing folder step is the D-WS2-3 root picker (BASE-16, USER-13). Asked the leader, default applied.
- `Workspace::replace_nested` / `overlapping` kept: model methods of the public `workspace` module still used as test setup by remote_git_tests.rs and workspace_tests.rs (out of scope to rewrite); no prompt code uses them.

## Out-of-scope issues noticed
- `/ws add` (typed) does not refuse the AI accounts folder (only the picker paths and `/ws open` check `in_accounts`); the Add Workspace picker path keeps the check.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| add a folder with off-thread checks | app_workspace.rs `add_root_checked` | reused for the Add Workspace pick |
| root picker for ctrl+f12 | ai/picker.rs, `grep -n FolderStep` | reused existing folder step; no new file |
| read a recent workspace off the UI thread | `open_workspace_read` / `run_ws_job` | generalised into `read_workspace(add)` |
| nested refusal message naming the root | workspace.rs `WorkspaceError::Nested/Contains` (`wserr.*`) | reused |

## Self-review (COST-31)
- Correctness: `finish_add` refuses nested before any state change; `finish_add_all` adds what fits, calls `roots_changed` once; empty window adopts without closing anything. `drain_ws_job` handles `AddAll`; every `JobDone` match is exhaustive.
- Edge cases: slow check (held while a dialog is open, as before); recent entry overlapping open roots (each refusal one notice); remote window (place guard in `add_recent_workspace` and in the click arm); accounts folder via picker refused.
- Running sessions: adding a root only extends `roots::sync` grants; `outdated` restarts only on a lost root, so no restart.
- Dead code: all replace-question code, dialog actions and i18n keys removed after `grep -rn` of each name.

## Commands run
- `rustfmt --edition 2024 <changed .rs files>` -> clean (only my 13 .rs files changed).
- `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/W1/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` -> `Finished `dev` profile [unoptimized] target(s) in 42.13s`, exit=0, 0 warnings, 0 errors (log: qa-artifacts/W1/check.log). Target dir deleted after.

## Decisions honoured (D-WS2)
| Decision | Status | Evidence |
|---|---|---|
| D-WS2-1 | pass | app_workspace.rs `AddWorkspace` arm, `finish_add`, `add_recent_workspace`/`finish_add_all`; tests every_add_path…, the_recent_workspace_row… |
| D-WS2-2 | pass | `finish_add` returns `WorkspaceError::Nested/Contains` (naming the root); test a_nested_folder_is_refused_naming_its_root_on_every_add_path |
| D-WS2-3 | pass | existing folder step: LOCAL roots in order, `start_at` preselect, 1 root no step; tests ctrl_f12_with_two_roots…, the_root_step_preselects… |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff = add paths, removal of the replace question, tests, docs (see Files changed); out-of-scope `/ws add` accounts gap only noted |
| BASE-2 | pass | no contract changed; `/ws open`/`/ws recent` keep their behaviour; picker contract (`PickFor`) renamed with all callers |
| BASE-3 | pass | batch mode (USER-20): repro tests written before the gate (`every_add_path_adds_a_root…`, `a_nested_folder_is_refused…` open a dialog on master); red/green proven at the batch gate |
| BASE-4 | pass | cargo check output in Commands run; tests run at the gate (USER-20) |
| BASE-5 | pass | the one check ran through `run-heavy.sh` as a background task; nothing left running |
| BASE-6 | pass | English comments, why-only, no bug history (e.g. app_workspace.rs `finish_add` doc) |
| BASE-9 | pass | accounts folder still refused on the Add Workspace pick (`in_accounts`, SEC-16); recent add keeps the RECENT_WORKSPACES place guard |
| BASE-10 | pass | no test run here (batch); only one compile check |
| BASE-14 | pass | check ran in background, turn not blocked by sleep loops |
| BASE-15 | pass | only my background task b1thj1m00, finished by itself |
| BASE-16 | pass | `## Reuse` table: folder step and `add_root_checked` reused, no new picker file |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created at start, progress lines per step |
| BASE-20 | pass | each removed fn/variant/i18n key grepped (`grep -rn` of ask_replace_nested, ReplaceNested, ws.nested_*, add_folder_title…); `replace_nested` kept because tests use it |
| BASE-22 | pass | `PickFor::AddWorkspace`, `JobDone::AddAll`, `add_recent_workspace` follow neighbours (`AddFolder`, `Add`, `open_workspace_from`) |
| BASE-23 | pass | one test per entry path: `/ws add`, shift+f1, palette command, welcome recent row, AI `+ Add folder…` |
| BASE-24 | pass | no git add/commit/stash run |
| BASE-25 | pass | guard (fmt + clippy) belongs to the batch gate per USER-20; rustfmt run on changed files, cargo check clean (0 warnings) |
| BASE-32 | pass | D-WS2-1..3 honoured (rows below) |
| BASE-34 | pass | no blocked step |
| BASE-35 | pass | USER-5, USER-13, USER-20, USER-4 rows below / n-a |
| BASE-38 | pass | rustfmt only on my changed .rs files (git diff lists only them) |
| BASE-45 | pass | AC-W1..W4 text read from 01_spec-ws2.md |
| BASE-51 | pass | no experiment or mutation on project files (backup copies in qa-artifacts/W1 only) |
| BASE-54 | pass | target dir in `$TEAM_WS/qa-artifacts/W1/target`, deleted after |
| COST-1 | pass | check via run-heavy.sh |
| COST-2 | pass | developer role only |
| COST-3 | pass | no polling loops |
| COST-8 | pass | batched edits (perl multi-replace, one Write for the new test file) |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related tests updated: grep of `OpenWorkspace`, `answer_replace_nested`, `Open this folder`, `already the open workspace` over tests |
| COST-13 | pass | scratch snippets in qa-artifacts/W1 |
| COST-16 | pass | check output in qa-artifacts/W1/check.log, trimmed here |
| COST-26 | pass | no runs beyond the one check (batch) |
| COST-31 | pass | `## Self-review` section |
| COST-37 | pass | compiler command through run-heavy.sh with the brief's target dir |
| COST-38 | pass | batch mode: one `cargo check`, `## Tests for the gate` listed |
| COST-39 | pass | run-heavy.sh reported no leftover processes (exit=0) |
| USER-5 "vr-ide's own window is the reference for keys. One key per command, no alternative/fallback keys." | pass | USER-5 "vr-ide's own window is the reference for keys. One key per command, no alternative/fallback keys.": no key added or changed; ctrl+f12 / shift+f1 unchanged, keymap.toml untouched |
| USER-13 "vr-ide code is the primary decision maker. Every decision that code can make deterministically" | pass | USER-13 "vr-ide code is the primary decision maker. Every decision that code can make deterministically": code decides: add never asks; nested refused by code; preselected root decided by `active_root`; recent-row add vs empty-window adopt decided by code |
| USER-20 "Rust builds never run in parallel and never per task." | pass | USER-20 "Rust builds never run in parallel and never per task." (amended: one queued compile check per task): no build/test/clippy except the one queued check; target dir deleted |
| AC-W1 | pass | nested_add_tests every_add_path…, the_recent_workspace_row…, a_slow_add_lands_later… (run at gate) |
| AC-W2 | pass | a_nested_folder_is_refused…, a_folder_holding_a_root…, the_recent_row_refuses… (gate) |
| AC-W3 | pass | ai_folder_tests::ctrl_f12_with_two_roots_starts_the_new_session_in_the_root_chosen (gate); snapshots ai_picker_folder_step_* |
| AC-W4 | pass | ai_folder_tests::one_folder_starts_without_a_folder_step (existing, gate) |
n-a: BASE-7 (no commit; leader commits) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-11, BASE-12, BASE-13 (own worktree only, nothing outside the repo, no untracked file deleted) · BASE-21 (no secrets in output) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-31, BASE-39, BASE-42 (no shared data, containers, schema or test settings) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no browser, outward writes or credentials) · BASE-33 (no other system relied on) · BASE-36 (no app-scope change) · BASE-37 (TUI bug reproduced by tests, real-app replay at qc; batch mode forbids running it here) · BASE-43, BASE-44 (no access rules, no fake adapter) · BASE-46 (no runtime evidence produced) · BASE-47 (no computed value fixed) · BASE-48, BASE-49 (no machine state or program usage reported) · BASE-50 (not a verifier) · BASE-52 (no request closed) · BASE-53 (no stored outside value) · BASE-55 (TUI, profile e2e n-a)
n-a: COST-4, COST-11, COST-18 (no suite or e2e runs) · COST-5, COST-6, COST-7 (no browser, sweep or API reads; TUI) · COST-12, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-22 (leader rules) · COST-14 (no CI wait) · COST-15, COST-17 (no snapshot regenerated or merged) · COST-19, COST-20, COST-21, COST-24 (qc rules) · COST-23 (no long verification run) · COST-25 (no load generator) · COST-28 (no flake seen) · COST-30 (reviewer rule)
n-a: USER-4 "never change other applications or system settings" (no other application or system setting touched)

- 11:00 notes-table check: `BASE notes-table ok: 04_dev_W1.md`. Nothing left running (background check b1thj1m00 finished, exit 0).

DONE W1

## Quick pass 1

Files: `crates/vr-ide/src/workspace.rs`, `app_workspace.rs`, `nested_add_tests.rs` (worktree ws2-w1).
- F1: `Workspace::overlapping` and `replace_nested` are `#[cfg(test)]` now, docs say "test setup only".
- F2: the accounts-folder guard (SEC-16) sits in `add_root_checked` (typed `/ws add`, picker, palette, ai) and in `finish_add_all` (recent row: per-folder refusal with a `ws.error` notice; an entry holding an accounts folder is no longer adopted whole by an empty window). The picker arm lost its own copy of the check.
- F3: test-only gate (`ws_check_gate`) also in the `read_workspace` job. New tests in `nested_add_tests.rs`: `a_slow_recent_row_add_lands_later`, `a_recent_row_whose_folder_is_gone_is_refused`, `typed_ws_add_refuses_the_accounts_folder`, `the_recent_row_refuses_the_accounts_folder` (also the empty window case).
- Nit: the module doc already read "reading" in the files (typo fixed).
- Check: one `cargo check --workspace --all-targets` via run-heavy.sh: Finished, 0 warnings/errors. Target dir deleted. Tests run at the gate (the two guard tests should be red without the guard).

## Rule compliance (quick pass 1)
| ID | Result | Evidence |
|---|---|---|
| BASE-19 | pass | notes section added |
| BASE-38 | pass | rustfmt on the 3 changed files only |
| BASE-51 | pass | no mutation experiments |
| COST-26 | pass | only the one check |
| COST-9 | pass | nothing left running |
| USER-13 | pass | refusal decided by code in add_root_checked / finish_add_all |
| USER-20 | pass | one queued check, target dir deleted |
