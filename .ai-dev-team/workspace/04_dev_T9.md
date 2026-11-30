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

## Fix round 1
### Progress
- read brief, common.md, review line 14:06, `## QC T9`, qc/g.sh; review minors read from the board line only (no review_T9.md): refusal label, close-before-swap order
- app_workspace.rs: refusal label per action (`replace_allows_switch(action)`: "Add Folder: …" on the D31 path); swap tried on a workspace copy before anything closes; AI picker whose folder lies in a replaced root rebuilt after the swap
- tests: nested_add_tests.rs +5 (picker, session inside new root, Save all, Save all failure, project-replace refusal), AI-session test extended with the picker check; search_tests.rs `held_apply`, `wait_search` made pub(crate)
- first related run started (background, run-heavy)
- first related run: `nested_add_tests:: workspace::` → 17 passed, 0 failed (fix1_test1 in task output)
- added `a_replace_the_roots_no_longer_allow_closes_nothing`; red proof (picker check + refused-swap label mutated) → 3 FAILED, restored identical
- wider related run: 245 passed, 1 failed = `slash_tests::render_slash_mode` (stale snapshot, see below; not mine); guard as written exit 0

### Findings addressed
| finding | fix | test |
|---|---|---|
| Major: AI picker still "Start in <replaced folder>" (QC g1) | `replace_nested_now`: after the swap, a picker whose folder lies in a replaced root outside the new one is rebuilt (`Picker::build` with `new_tab_dir`, `back` kept). Covers both the open picker and the empty-state picker `ai::close` rebuilds on the old roots when the last session closes | `an_open_ai_picker_is_rebuilt_for_the_new_root` (g1 as a test), `replace_names_and_closes_ai_sessions_of_the_replaced_root` (picker folder == new root) |
| Major: Save all untested | — | `save_all_writes_the_closing_files_then_replaces` (disk "x2", inside-new file stays modified and unsaved, roots == [sub]); `a_failed_save_all_leaves_workspace_and_buffers_unchanged` (read-only dir + file: roots, open files, edits, disk unchanged, no "replaced" notice) |
| Major: project-replace refusal untested | — | `replace_is_refused_while_a_project_replace_writes` (held apply worker: Replace refused at the first question with "Add Folder: a replace is running", direct unsaved-answer also refused, roots unchanged; after the worker ends Replace works) |
| Minor: refusal label | `replace_allows_switch(action)`: the D31 path says "Add Folder: …", the switch keeps "Open Workspace: …"; a refused swap says "Add Folder: <error>" (was "workspace: …") | refusal test above; `a_replace_the_roots_no_longer_allow_closes_nothing` |
| Minor: close-before-swap order | swap tried on a `Workspace` clone first; a refused swap returns before any session, terminal or file closes; the clone is installed after the closes | `a_replace_the_roots_no_longer_allow_closes_nothing` (roots changed under the open question: nothing closes, Add Folder notice) |
| QC not-run: AI session in the replaced folder | behaviour: named in the question note, closed (process ends) on Replace, a session whose root is inside the new folder keeps running | existing test (process gone within 10 s) + `an_ai_session_inside_the_new_root_keeps_running` (fake agents from `ai_tests::ai_app`, no real claude/codex) |

### Files changed (round 1)
- crates/vr-ide/src/app_workspace.rs: `replace_allows_switch(action)` label, `replace_nested_now` order (clone-first swap) + picker rebuild
- crates/vr-ide/src/nested_add_tests.rs: +6 tests, 1 extended
- crates/vr-ide/src/search_tests.rs: `held_apply`, `wait_search` → `pub(crate)` (reused by the refusal test; outside the brief's file list, test-only)

### Commands (trimmed)
- `cargo test -p vr-ide --lib -- nested_add_tests:: workspace::` (run-heavy) → `test result: ok. 17 passed; 0 failed`
- red proof: copy `qa-artifacts/T9/fix1/app_workspace.rs.orig`; picker condition `false &&`, refused-swap label back to `workspace:` → `cargo test -p vr-ide --lib -- nested_add_tests::` → `FAILED. 9 passed; 3 failed` (`an_open_ai_picker_is_rebuilt_for_the_new_root`, `replace_names_and_closes_ai_sessions_of_the_replaced_root`, `a_replace_the_roots_no_longer_allow_closes_nothing`); `cp` back, `cmp` → `restored-identical` (log `qa-artifacts/T9/fix1/red.log`)
- after the last test was added: `cargo test -p vr-ide --lib -- nested_add_tests:: workspace:: workspace_tests:: workspace_ui_tests:: empty_workspace_tests:: slash_tests:: ai_tests:: dialog_tests:: search_tests::` → `245 passed; 1 failed; 1 ignored` — every nested_add_tests (12) green; the one failure is `slash_tests::render_slash_mode`: the snapshot's background rows (welcome screen behind the F1 window) shifted one line; the .snap is unchanged since c8675ed while welcome.rs changed in the T10 disk-row merge (4c0ab54 / da60ee4) — stale after T10, same class as the 6 terminal snapshots the brief names; not regenerated, the `.snap.new` my run wrote was deleted (log `qa-artifacts/T9/fix1/guard.log`)
- guard as written: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` (clippy via run-heavy) → exit 0 (only manifest "unused dependency" lints, not errors; log `qa-artifacts/T9/fix1/guard2.log`)
- formatting: `rustfmt --edition 2024` on the three changed files only
- not-run: --tui replay of g1 on a fresh binary (no release/debug binary build asked; the g1 sequence is replayed as `an_open_ai_picker_is_rebuilt_for_the_new_root`, red before / green after); qc may rerun `qa-artifacts/T9/qc/g.sh g1`

### Reuse
| need | reused |
|---|---|
| held project replace | `search_tests::held_apply`, `wait_search` (made crate-visible) |
| fake agents | `ai_tests::ai_app`, `ai::open_tool`, `ai::open_picker` |
| picker rebuild | `ai::picker::Picker::build` + `commands::terminal::new_tab_dir` (what `ai::start_folder` does) |

### Rule compliance (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status`: app_workspace.rs, nested_add_tests.rs, search_tests.rs (test-only visibility, stated) |
| BASE-3 | pass | red proof above: 3 FAILED under the mutation, green after restore |
| BASE-4 | pass | trimmed outputs above; logs in `qa-artifacts/T9/fix1/` |
| BASE-5 | pass | tests/clippy via run-heavy; no server/watcher/browser |
| BASE-6 | pass | English; comments say why (clone-first swap, picker built on old roots) |
| BASE-9 | pass | swap re-checked on the stored roots before anything closes; refusal during a project replace kept at both questions |
| BASE-10 | pass | related test filters + mapped guard only |
| BASE-11 | pass | no stash/checkout/reset; mutation undone by `cp` |
| BASE-14 | pass | long runs in background, turn ended until each notification |
| BASE-15 | pass | nothing stopped; no pkill/killall |
| BASE-16 | pass | `### Reuse` above |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | `### Progress` lines |
| BASE-23 | pass | all paths of the replace go through `replace_nested_now` (`/ws add` sync and the async drain → `finish_add` → question → `answer_replace_nested[_unsaved]`) |
| BASE-24 | pass | no git add/commit/stash |
| BASE-25 | pass | guard run exactly as written, exit 0 |
| BASE-32 | pass | D31 texts unchanged; refusal now names the action the user took (Add Folder) |
| BASE-37 | pass | defect replayed as a test: g1 sequence red (picker folder == old root) → green; live --tui replay not-run (stated above) |
| BASE-38 | pass | rustfmt on the three changed files only |
| BASE-45 | pass | AC-16 `01_spec.md:62`, D31 decisions.md:34 |
| BASE-46 | pass | no qc evidence claimed; live replay left to qc |
| BASE-51 | pass | copy in `qa-artifacts/T9/fix1/app_workspace.rs.orig`, `cp` back, `cmp` → restored-identical |
| COST-1 | pass | run-heavy for builds/tests |
| COST-2 | pass | developer related tests + guard only |
| COST-3 | pass | no sleep/until/pgrep loops |
| COST-8 | pass | Edit tool and `perl -pi -e`, heredoc appends to test/notes files; no python heredocs |
| COST-9 | pass | all my background tasks (bktr13uvj, bt27yzlli, bibbxhxvp, b2e5cd1yf) completed; nothing running |
| COST-10 | pass | related set as round 0 plus search_tests (helper visibility changed) |
| COST-15 | pass | no golden regenerated; stray `.snap.new` deleted |
| COST-16 | pass | full logs in files, summary lines read |
| COST-19 | pass | fix round: only tests of the changed files rerun (+ guard once at the end) |
| AC-16 | pass | 12 nested_add_tests green, incl. picker, Save all, Save all failure, refusal, AI sessions |
| D31 | pass | Replace/Cancel, Cancel default, texts, unsaved question unchanged; asserted in the round-0 tests (still green) |

n-a: BASE-2 (no wire contract) · BASE-7 (no commit) · BASE-8 (no dependency change) · BASE-12 (nothing written outside the repo/team dirs) · BASE-13 (only my own `.snap.new` deleted) · BASE-20 (nothing removed) · BASE-21, BASE-22 (no secrets or new names of config/env) · BASE-26 (not a rewrite) · BASE-27, BASE-30, BASE-31, BASE-39 (no db/demo/container/schema) · BASE-28 (no third-party code) · BASE-29, BASE-41 (no browser/credentials) · BASE-33 (no other system relied on) · BASE-34 (nothing blocked) · BASE-35 (no USER-n line) · BASE-36 (single app) · BASE-40 (no outward writes) · BASE-42 (no test-runner settings) · BASE-43 (no access rule) · BASE-44 (no fake data adapter) · BASE-47 (no computed value) · BASE-48 (no machine state claimed) · BASE-49 (no installed program probed) · BASE-50 (developer)
n-a: COST-4, COST-18 (no full suite) · COST-5 (nothing started) · COST-6 (no web sweep) · COST-7 (no API/DOM reading) · COST-11 (no e2e) · COST-12, COST-21 (leader/qc rules) · COST-13 (no throwaway scripts; only a backup copy and logs in `qa-artifacts/T9/fix1/`) · COST-14 (no CI wait) · COST-17 (no snapshots) · COST-20 (no re-check)

DONE T9 (fix round 1)

## Quick pass 1

Worktree `.claude/worktrees/t9q` (branch t9q, from master d78d759).

- Finding 1 (recovery notice on a refused swap): `replace_nested_now` now returns `bool`; the Discard branch shows the recovery notice only when the swap succeeded. Test `a_refused_discard_shows_the_refusal_not_the_recovery_notice` added. It was NOT red before the fix: `replace_nested` refuses only a repeat of an existing root, and `overlapping` excludes equal paths, so on a refusal nothing closes and `keep_discarded` returns no files. The path is unreachable today; the change is hardening and the test a regression guard.
- Finding 2 (BASE-16): the picker rebuild reuses `ai::start_folder` (now `pub(crate)`), duplicate removed.
- Commands: `cargo test -p vr-ide --lib nested_add_tests::` 13 passed (incl. the new one); guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` clean (exit 0).
- No red-proof mutation was made, so there is no backup copy to cmp.

| Rule | Result |
|---|---|
| AC-16 | pass |
| BASE-16 | pass |

---

# T9 (team board, D110) — rename the team state folder to .vr-team/
Worktree: .claude/worktrees/t9 (branch team/t9). The section above is an older T9 of another board, kept as it was.

## Progress
- grep: references in 14 files of assets/team + docs/team.md; renamed with one `perl -pi` substitution (`\.ai-dev-team` → `.vr-team`), guard diff reviewed line by line
- added `rule-checks.sh migrate-state [repo]`; resolve snippet in team-paths.md calls it first (before `mkdir -p $TEAM_WS`); §4 step 0; dev-team SKILL.md Phase 0 step 1 + `state folder` item on the phase0 checklist line
- docs/team.md "Project state folder" section; CHANGES.md row (keeps AI_DEV_TEAM_* envs, heavy lock, ~/.local/state/ai-dev-team)
- check-team.py: cases 16 (guard) and 17 (migrate-state on temp repos); red check on a scratch copy; cargo guard green

## Files changed
- assets/team/vr-team/hooks/leader-guard.py: ALLOWED_DIRS, TEAM_WRITE, find_root marker, guard_off / monitor local.md paths, bash_denied team-dir pass, SCRATCH_PATH, QA_ARTIFACTS, monitor_write_denied, messages — all `.vr-team` now; the old name is not mentioned at all
- assets/team/vr-team/skills/project-profiling/references/rule-checks.sh (paths + new `migrate_state` + usage), run-heavy.sh (local.md lookup), monitor-scan.py, golden-diff.py
- assets/team/vr-team/skills/dev-team/SKILL.md, references/team-paths.md, references/rule-packs.md; skills/implementation, monitor, project-profiling SKILL.md; agents/monitor.md
- assets/team/check-team.py, assets/team/CHANGES.md, docs/team.md

## Design notes
- migrate-state: no old folder → silent exit 0; old is a link or a file, or `.vr-team` already exists → moves nothing, exit 1, "ask the user"; tracked files → `git mv` (renames the directory whole, so local.md and untracked files move too; the renames end up staged — the helper's documented effect); no tracked files / not a repo → `mv`; failure → exit 2.
- The guard only knows `.vr-team/`: a repo with only the old folder is not a run root, so the leader's migration call is not blocked; after the rename the guard applies as before.
- Unchanged on purpose (machine-wide, shared with sessions still on the old plugin): `AI_DEV_TEAM_*` env names, `${TMPDIR:-/tmp}/ai-dev-team-heavy.lock`, `~/.local/state/ai-dev-team/{monitor,qa-tools}`, the guard's per-session marker and cache file names in the private temp dir.

## Rust references (not edited)
- `grep -rln '\.ai-dev-team' crates`: only crates/vr-ide/src/orch/testdata/02_tasks.md, 02_tasks-p2.md, 02_tasks-team.md (orch, out of scope). No other .rs file names the folder; crates/vr-ide/tests/team_content.rs unchanged.

## Evidence
```
$ python3 assets/team/check-team.py assets/team/vr-team
ok: 40 files, 21 rule packs (BASE:54, COST:23, ... MON:9)
# red check: scratch copy with the old name added to ALLOWED_DIRS / bash_denied and the both-exist branch disabled
vr-team/hooks/leader-guard.py: leader Write under the old state folder: allowed, want deny ('')
vr-team/hooks/leader-guard.py: leader sed -i naming the old state folder: allowed, want deny ('')
vr-team/hooks/leader-guard.py: names the old state folder .ai-dev-team/ (D110: it is .vr-team/)
vr-team/skills/project-profiling/references/rule-checks.sh: migrate-state must stop and move nothing when both folders exist: 0
$ CARGO_TARGET_DIR=<wt>/target-t9 $TEAM_BIN/run-heavy.sh cargo test -p vr-ide --test team_content
test embedded_content_matches_the_tree ... ok
test real_tree_passes_the_check ... ok
test seeded_defects_fail_the_check ... ok
test result: ok. 3 passed; 0 failed   (target-t9 deleted afterwards)
$ grep -rn '\.ai-dev-team' assets/team docs/team.md
CHANGES.md:18, docs/team.md:74 (migration paragraph), dev-team/SKILL.md:139 + :142 (Phase 0 migration step / checklist item),
team-paths.md:55 (§4 step 0), rule-checks.sh:72,690,693 (migrate-state helper) — nothing else
$ bash -n rule-checks.sh → ok
```

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-7 | pass | nothing staged or committed; only working-tree changes |
| BASE-10 | pass | only check-team.py and the team_content guard run |
| BASE-14 | pass | cargo run in background through run-heavy.sh, no sleep/poll |
| BASE-15 | pass | no pkill/killall; nothing of others stopped |
| BASE-16 | pass | reused hook_run/expect_hook and the temp-repo pattern already in check-team.py |
| BASE-19 | pass | this notes section |
| BASE-25 | pass | check-team.py + cargo team_content green |
| COST-9 | pass | no server/watcher left; target-t9 removed |
| D110 | pass | folder renamed everywhere; migration never merges; env names and heavy lock kept, stated in CHANGES.md |
| SEC-T13 | pass | guard allowlist is exactly ('.vr-team', '.claude'); old name gets no pass (case 16 + red check) |
| SEC-T18 | pass | monitor local.md / write confinement cases (14b, D107) still pass under .vr-team |

BASE-25 ok: python3 assets/team/check-team.py assets/team/vr-team
BASE-25 ok: cargo test -p vr-ide --test team_content (3 passed)

## Quick pass (review_T9-team.md, 3 minors; working tree only, not staged)
- Minor 1: rule-checks.sh migrate_state lists `git ls-files --deleted` under the old folder before `git mv`; if there are any, it names them and says to commit the deletions (`git rm --cached`) or restore the files, then exits 2 with nothing moved. The resolve-snippet STOP text in team-paths.md no longer talks about merging for every failure.
- Minor 2: when both folders exist, the stderr message lists the old folder's files (up to 20) and the `git grep -n -F` that finds the stale path. Nothing is merged. Documented in team-paths.md §4 step 0 and the usage header.
- Minor 3: worktree_team_files passes `.vr-team "$legacy"` (old name) as pathspecs in the diff and status calls, and the usage header says so.
- Pre-existing bash_denied note left unchanged, as asked.
- check-team.py case 17 now also checks the both-folders file list, a tracked file deleted on disk, and worktree-team-files on old-name files (committed and left in the worktree).
- Red check on a scratch copy with the three fixes reverted: the 3 new problems appear (`should name the old folder's files`, `should name a tracked file deleted on disk`, `should list old-name team files`).
```
$ python3 assets/team/check-team.py assets/team/vr-team
ok: 40 files, 21 rule packs (BASE:54, ... MON:9)
$ CARGO_TARGET_DIR=<wt>/target-t9 $TEAM_BIN/run-heavy.sh cargo test -p vr-ide --test team_content
test result: ok. 3 passed; 0 failed   (target-t9 deleted)
```
BASE-25 ok: python3 assets/team/check-team.py assets/team/vr-team
