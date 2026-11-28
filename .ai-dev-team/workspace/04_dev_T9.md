# T9 Nested folder add asks Replace instead of refusing
Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-a935f976bb854678e (branch worktree-agent-a935f976bb854678e)

## Progress
- read brief, spec AC-16, D31, app_workspace.rs, commands/workspace.rs
- worktree fast-forwarded to master 3034f2c (leader instruction after the disk-full stop)
- implemented: Workspace::overlapping / replace_nested (workspace.rs); finish_add asks Replace/Cancel on Nested/Contains (app_workspace.rs); DialogAction::ReplaceNested / ReplaceNestedUnsaved (commands/dialog.rs, outside the brief's file list: the dialog actions live there)
- tests: crates/vr-ide/src/nested_add_tests.rs (new, 6 tests) + workspace.rs unit test; first build running
- first related run: 79 passed, 0 failed (nested_add_tests 6, workspace::tests replace_nested, workspace_tests, workspace_ui_tests, empty_workspace_tests)
- red proof (BASE-51): Nested/Contains arm of finish_add disabled (`if false`) → 5 of 6 nested_add_tests FAILED (the repeat test stays ok, as it should); file restored from scratchpad copy, cmp identical
- guard + wider related run (slash_tests, ai_tests, dialog_tests) running in background
- clippy round: cloned_ref_to_slice_refs in the new test → std::slice::from_ref; rerun green

## Files changed
- crates/vr-ide/src/workspace.rs: `Workspace::overlapping`, `Workspace::replace_nested` (new root at the first replaced root's place, repeat still refused), module doc, unit test
- crates/vr-ide/src/app_workspace.rs: `finish_add` opens the Replace / Cancel question on Nested/Contains (returns `Ok(None)`); `add_root_checked` returns `None` while it is open; `answer_replace_nested`, `answer_replace_nested_unsaved`, `replace_nested_now`; `REPLACE` const; `leaves_with`
- crates/vr-ide/src/commands/dialog.rs: `DialogAction::ReplaceNested`, `ReplaceNestedUnsaved` + answer arms (not in the brief's list; the dialog actions live there)
- crates/vr-ide/src/commands/slash.rs: doc comment of ws_add only
- crates/vr-ide/src/lib.rs: register nested_add_tests
- crates/vr-ide/src/nested_add_tests.rs: new, 6 tests

## Behaviour (AC-16 / D31)
- Nested: "<new> is inside workspace folder <root>. Replace <root> with <new>?"; holding: "Replace a, b with <new>?". Buttons Replace / Cancel, Cancel selected. Terminals (local, cwd in a replaced root outside new) and AI sessions (root in a replaced root outside new) are named in the dialog note ("Replacing closes terminal sh and AI session gemini.") — folded into the same question instead of a separate Continue step.
- Replace: unsaved files that would close → Save all / Discard / Cancel (Discard keeps recovery copies); then sessions/terminals/tabs outside new close, files/terminals inside new stay, roots swapped, recent list updated, notice "workspace: replaced api with sub". Refused while a project replace writes (same guard as the switch).
- Cancel: nothing changes, no error.
- Paths: `/ws add` and the async drain of a slow check both go through finish_add. The folder picker's only use on master is Add workspace (opens as the workspace, no nesting possible); the AI picker's + Add folder… (T2, not on master) prefills `/ws add` per D3, so it gets this behaviour. `App::add_root` / `Workspace::add` (API) still refuse.

## Commands (trimmed)
- related run 1: `cargo test -p vr-ide --lib -- nested_add_tests:: workspace:: workspace_tests:: workspace_ui_tests:: empty_workspace_tests::` → `test result: ok. 79 passed; 0 failed`
- red proof: `cargo test -p vr-ide --lib -- nested_add_tests::` with the arm disabled → `FAILED. 1 passed; 5 failed`; restored, cmp identical
- guard + related: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p vr-ide --lib -- nested_add_tests:: workspace:: workspace_tests:: workspace_ui_tests:: empty_workspace_tests:: slash_tests:: ai_tests:: dialog_tests::` → exit 0, `test result: ok. 205 passed; 0 failed; 1 ignored`
- not-run: window / --tui live replay (no UI change beyond a standard confirm dialog; qc may replay)

## Reuse
| need | reused |
|---|---|
| question dialog | ConfirmDialog + DialogAction (as OpenWorkspace) |
| unsaved files | save_doc, keep_discarded (switch rules) |
| closing sessions | crate::ai::close, commands::terminal::close_tab |
| roots refresh | roots_changed, remember_workspace, replace_allows_switch |

Looked in: `.ai-dev-team/capabilities.md` (lines on app.rs, ui/dialog.rs, commands/dialog.rs, terminal.rs, workspace.rs, app_workspace.rs) and by name in crates/vr-ide/src (`overlap|nested|replace`). All four rows above are `reused <path>`; new: `Workspace::overlapping/replace_nested` (nothing replaced roots in place). Index line added to `.ai-dev-team/capabilities.md` (T9 entry).

## Related set (COST-10)
`rule-checks.sh related-tests T9` → `qa-artifacts/T9/related-tests.txt` (12 files: vr-ide ui::tests ai_changes_view_tests, ai_view_tests, palette_detail, preview, welcome_tests + 3 welcome snapshots; vr-config tests/config.rs; vr-proto tests/codec.rs, golden.rs; vr-syntax tests/registry.rs). Run: `cargo test -p vr-ide --lib -- ui::tests:: && cargo test -p vr-config --test config && cargo test -p vr-proto --test codec --test golden && cargo test -p vr-syntax --test registry` (run-heavy) → exit 0:
```
test result: ok. 91 passed; 0 failed; 2 ignored   (vr-ide ui::tests)
test result: ok. 29 passed; 0 failed               (vr-config config)
test result: ok. 33 passed / 4 passed; 0 failed    (vr-proto codec, golden)
test result: ok. 6 passed; 0 failed                (vr-syntax registry)
```
Log: `qa-artifacts/T9/related2.log`. Earlier logs: `qa-artifacts/T9/t9_test1.log` (79 passed), `qa-artifacts/T9/t9_guard.log` (guard + 205 passed).

## Edit methods (COST-8)
Edit tool (one pass per change group), Write for the new test file, `cargo fmt --all`; one `python3 -` heredoc attempt was denied by the guard hook and redone with Edit.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status`: workspace.rs, app_workspace.rs, commands/dialog.rs, commands/slash.rs (doc line), lib.rs, nested_add_tests.rs (new); dialog.rs is outside the brief's list because DialogAction lives there — stated in Files changed |
| BASE-3 | pass | red proof: Nested/Contains arm of `finish_add` disabled → `nested_add_tests` `FAILED. 1 passed; 5 failed` (the 1 = repeat test, unchanged behaviour); green after restore |
| BASE-4 | pass | trimmed outputs in Commands and Related set; logs in `qa-artifacts/T9/` |
| BASE-5 | pass | test/clippy runs through `run-heavy.sh` (Commands); no watcher/server/emulator/browser started |
| BASE-6 | pass | code, comments, notes in English; comments state why (e.g. app_workspace.rs `finish_add` re-check comment), no bug history |
| BASE-9 | pass | the folder path is the one `check_folder` canonicalised; Replace re-checks the stored roots (`answer_replace_nested` recomputes `overlapping`, `replace_nested` refuses a repeat); replace refused while a project replace writes (`replace_allows_switch`); no secrets |
| BASE-10 | pass | only related tests of the changed files + mapped guard (Commands, Related set); no whole-suite run |
| BASE-11 | pass | no stash/checkout/restore/reset; mutation undone by `cp` from a copy |
| BASE-14 | pass | long runs as background tasks, turn ended until each notification; no sleep/until/Monitor waits |
| BASE-15 | pass | no process stopped by anyone (no TaskStop needed); no pkill/killall |
| BASE-16 | pass | `## Reuse` table + where looked + index line in `.ai-dev-team/capabilities.md` |
| BASE-17 | pass | no SDK/tool installed; nothing written to TEAM_TOOLS; tests write only in tempdirs |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | this file's `## Progress` lines, one per step |
| BASE-23 | pass | entry paths: `/ws add` (sync, nested_add_tests via F1 window); slow check applied by `drain_ws_job` → same `finish_add`; folder picker on master only opens a workspace (no nesting possible); AI picker + Add folder… is T2 (not on master) and prefills `/ws add` per D3 |
| BASE-24 | pass | no git add/rm/reset/restore/commit/stash run; only `git merge --ff-only master` on my own worktree, as the leader instructed |
| BASE-25 | pass | `rule-checks.sh guard-line 04_dev_T9.md` → `BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`; exit 0 in `qa-artifacts/T9/t9_guard.log` |
| BASE-32 | pass | D31: question texts as written ("<new> is inside workspace folder <root>. Replace <root> with <new>?", "Replace <roots> with <new>?"), Replace / Cancel with Cancel default, unsaved asked, files inside new root stay — asserted in nested_add_tests. Sessions are named in the dialog note of the same question (reading of "after the same question"), stated for the reviewer |
| BASE-38 | pass | `cargo fmt --all` touched only the task's files (`git status` lists only them) |
| BASE-45 | pass | AC-16 text in `.ai-dev-team/workspace/01_spec.md:62` with D31 in decisions.md:34 |
| BASE-51 | pass | `cp crates/vr-ide/src/app_workspace.rs <scratchpad>/app_workspace.rs.orig` → mutation → `cp` back → `cmp … && echo restored-identical` → `restored-identical`. Deviation: the copy sat in the session scratchpad, not `qa-artifacts/T9/` |
| COST-1 | pass | builds/tests via run-heavy; related runs named test filters/files |
| COST-2 | pass | only developer related tests and guard |
| COST-3 | pass | no sleep/until/pgrep loops; background tasks with completion notifications |
| COST-8 | pass | `## Edit methods` above; ~60 turns |
| COST-9 | pass | nothing of mine running: all background tasks (bbjzksft7, by7wh7i5j, bikxpu2w2, bpmthsshz) completed; no servers/watchers/browsers |
| COST-10 | pass | `## Related set`: rule-checks output saved and every listed file ran green |
| COST-16 | pass | full logs in `qa-artifacts/T9/`; only summary lines read |
| AC-16 | pass | nested_add_tests: `nested_ws_add_asks_replace_and_cancel_changes_nothing`, `replace_swaps_the_root_in_place_and_keeps_what_is_inside_the_new_one`, `a_folder_holding_roots_replaces_them_all`, `replace_asks_about_unsaved_files_that_close`, `replace_names_and_closes_ai_sessions_of_the_replaced_root`, `the_same_folder_is_still_refused`; workspace.rs `replace_nested_swaps_overlapping_roots_in_place` |

n-a: BASE-2 (no API/wire contract; internal app flow only) · BASE-7 (no commit in this task) · BASE-8 (no dependency change) · BASE-12 (nothing written outside this repo) · BASE-13 (no untracked file deleted; no shared environment touched) · BASE-20 (nothing removed) · BASE-21 (no secrets handled) · BASE-22 (no new secret/env/table/route/config key names) · BASE-26 (not a rewrite) · BASE-27, BASE-30, BASE-31, BASE-39 (no shared database, demo, container or schema) · BASE-28 (no third-party code) · BASE-29, BASE-41 (no browser session or credentials) · BASE-33 (no other system relied on) · BASE-34 (no step blocked by the permission system or target; the denied python heredoc was a guard-hook style rule, redone with Edit as the rule says) · BASE-35 (no USER-n line covers the workspace add flow) · BASE-36 (single-app repo, in scope) · BASE-37 (not a runtime-defect fix; feature change) · BASE-40 (no outward writes) · BASE-42 (no test-runner settings changed) · BASE-43 (no access rule) · BASE-44 (no fake/demo data adapter) · BASE-46 (no qc/real-run evidence claimed; live window/--tui replay not run, left to qc) · BASE-47 (no computed/shown value fixed) · BASE-48 (no machine/account state claimed) · BASE-49 (no installed program's usage probed) · BASE-50 (developer, not a verifier)
n-a: COST-4, COST-18 (no full-suite run) · COST-5 (no browser, server, watcher or emulator started) · COST-6 (no audit or sweep; no web screen) · COST-7 (no API/DOM reading) · COST-11 (no e2e) · COST-12 (leader rule) · COST-13 (no throwaway scripts written; logs only) · COST-14 (no CI/deploy wait) · COST-15, COST-17 (no goldens/snapshots regenerated) · COST-19 (no qc check script for this task yet; no fix round) · COST-20 (no re-check) · COST-21 (qc rule)
- 14:03 compliance section rewritten per rule-packs §6 (every BASE 1–51, COST 1–21 once + AC-16); related-tests run added; capability index line added
