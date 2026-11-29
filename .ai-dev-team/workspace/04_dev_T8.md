# T8 Keys: ctrl+shift+s/r scoped search/replace, space space go-to-file, ctrl+i edit mode, context ctrl+w/ctrl+n

Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-a5678d1a256a68ae2 (branch worktree-agent-a5678d1a256a68ae2)
Base: 7e0f00a. The worktree HEAD was at b90dac5 (2 commits behind master), so I fast-forwarded it
(`merge --ff-only 7e0f00a`, clean tree, no checkout/stash). Nothing staged or committed.
The worktree isolation refuses writes to the shared checkout's TEAM_WS, so these notes and the
logs live in the worktree copy: `.ai-dev-team/workspace/04_dev_T8.md` and
`.ai-dev-team/workspace/qa-artifacts/T8/` (untracked; the leader may copy them over).

## Progress
- Read spec AC-14/15, D22/D24/D28/D29/D30, the USER-5 rewrite, keymap.toml, app.rs read-mode keys, search.rs/find.rs folder scope, explorer New File, vr-window key translation.
- Red: new `crates/vr-ide/src/context_keys_tests.rs`. 11 of 15 failed for the expected reasons. 4 passed on behavior that already existed: ctrl+w by focus, ctrl+n in the explorer, legacy Tab, and New File in the explorer's folder.
- Code: keymap.toml, search.rs, explorer.rs, app.rs, event_loop.rs. Tests updated for the new keys.
- Whole vr-ide lib (the helper rename touched 16 test files): 7 failures, all from the key change itself, fixed (below). Palette snapshot regenerated once.
- Red proof for the vr-window guard test by mutating a copy of key.rs (below), restored with cp, cmp identical.
- Final runs and guard: see Commands.

## What already existed (AC-14 "check what exists first")
- ctrl+w / ctrl+n in a focused terminal: `[terminal]` already binds terminal.close / terminal.new (D330; terminal_tests D330 tests). No change.
- ctrl+w elsewhere: the global file.close closes the active file tab. No change (pinned by `ctrl_w_closes_the_active_file_tab_outside_the_terminal`).
- AI panel: `[ai]` binds neither key, so ctrl+w / ctrl+n reach the agent (ai_tests:229). No change.
- ctrl+n with the explorer focused: `[explorer]` explorer.new asks File / Folder in the selection's folder. I **kept it** (the explorer's own table, earlier decision). Flagged for the leader: AC-14 literally says "a new file", but in the explorer the selection is the current folder.
- Folder-scoped project search (`search::open_folder`, FR-31) already existed and is reused.
- Window key translation (vr-window `key.rs`) already gives ctrl+i as `Char('i')`+ctrl (never Tab) and ctrl+shift+s as `Char('S')`+ctrl+shift. No change to vr-window code; a guard test was added.

## Changes
- `crates/vr-config/defaults/keymap.toml`: global `ctrl+shift+s` = search.workspace_folder, `ctrl+shift+r` = search.replace_workspace_folder; global `ctrl+r` (search.replace_project) removed; `[editor] ctrl+i` = editor.edit_mode. Header now states the rewritten USER-5 (the window is the key reference, desktop-taken keys excluded, ctrl+shift+letter / ctrl+i fine, --tui reaches them via f1). The read-mode built-ins comment says space space = Go to File. ctrl+n / ctrl+w comments describe the focus rules.
- `crates/vr-ide/src/commands/search.rs`: two new commands, "Search in Workspace Folder" and "Replace in Workspace Folder". `active_workspace_folder` = the root of the active file, else the root of the explorer's selected row. With such a root it calls `open_folder`; with none, every folder. Zero folders gives `needs_folder` (the existing add-a-folder notice). `find.replace_open` was added to `BOX_COMMANDS`, so the editor's ctrl+r still shows the replace row in the project box (one key per command; before, the global ctrl+r did this).
- `crates/vr-ide/src/commands/explorer.rs` `new_file`: the folder is the active file's folder (when the file is in a root), else the explorer's selected folder, else the active root. With the explorer focused it stays the explorer selection. `needs_folder("New File")` as before.
- `crates/vr-ide/src/app.rs`:
  - read mode `space space` runs file.goto (was app.palette); `space i` now only shows the hint.
  - `SPACE_HINT` = "space space: go to file".
  - editor.edit_mode no longer has the built-in "space i" key.
  - `key_hint` names a key this terminal cannot send as "<palette key> → <command title>". So the --tui read-mode hint reads "Read mode: f1 → Enter Edit Mode to edit" (D30), and the window's reads "Read mode: ctrl+i to edit".
- `crates/vr-ide/src/event_loop.rs` `legacy_unreachable`: ctrl+i and ctrl+m are unreachable (they send the Tab / Enter bytes). As a result the --tui startup notice lists ctrl+shift+s, ctrl+shift+r, ctrl+i and points to f1.
- Optional workspace.add_workspace move off shift+f1: **not done**. ctrl+shift+o is free, but T5 is editing the add-workspace path and the welcome button, and the brief says optional. Leader's call.

## Key table (before → after)
| Context | Key | Before | After |
|---|---|---|---|
| global | ctrl+r | search.replace_project | — (unbound; Replace in Project is palette only) |
| global | ctrl+shift+s | — | search.workspace_folder (Search in Workspace Folder) |
| global | ctrl+shift+r | — | search.replace_workspace_folder (Replace in Workspace Folder) |
| editor | ctrl+r | find.replace_open | unchanged; now also in the project box |
| editor | ctrl+i | — (removed in T21) | editor.edit_mode |
| read mode (built-in) | space i | editor.edit_mode | only the hint |
| read mode (built-in) | space space | app.palette | file.goto |
| global | f1 | app.palette | unchanged |
| global | ctrl+n | explorer.new_file (explorer selection's folder) | explorer.new_file (active file's folder → explorer folder → active root) |
| explorer / terminal | ctrl+n | explorer.new / terminal.new | unchanged |
| global / terminal | ctrl+w | file.close / terminal.close | unchanged |
| global | shift+f1 | workspace.add_workspace | unchanged |

## Tests
- Added `crates/vr-ide/src/context_keys_tests.rs` (15 tests): ctrl+shift+s by the active file's root; ctrl+shift+r with the same scope; scope from the explorer selection; every folder when none is active; the keys from the open find box; ctrl+r outside the editor no longer replaces; zero folders → notice for search / replace / New File; ctrl+n folder rules (3 tests); ctrl+w by focus; space space → file.goto only; ctrl+i edits and space i does not; a legacy Tab is not ctrl+i; the hint in the window and in --tui.
- Added `crates/vr-window/src/input/key/tests.rs::window_only_chords_stay_distinct` (ctrl+shift+s/r keep shift whatever the letter case of the logical key; ctrl+i with text "\t" or none stays `Char('i')`+ctrl).
- Red proof of it: a copy of key.rs went to `qa-artifacts/T8/key.rs.orig`, and `let chord = mods.control_key() || mods.alt_key()…` was mutated to `let chord = mods.alt_key()…`. Result: FAILED (`left: Some((Char('S'), SHIFT)) right: Some((Char('S'), SHIFT | CONTROL))`). Restored with cp; `cmp` identical.
- `event_loop::legacy_unreachable_chords`: ctrl+i, ctrl+m, ctrl+shift+s/r are unreachable.
- Updated:
  - `app_tests::space_i` helper → `ctrl_i` (ctrl+i as the window sends it); renamed in 16 test files.
  - `KEYSET_V2` / `REMOVED_V2` (app_tests and vr-config tests/config.rs) and vr-config `KNOWN`.
  - `default_keymap_obeys_user_5`, rewritten to the new rule: desktop keys excluded, one key per command, and only the user-named keys may be unsendable in --tui.
  - `legacy_terminal_notice_lists_only_unreachable_user_keys`: the default keymap's notice now lists exactly the 3 keys.
  - `every_keyset_v2_key_runs_its_command`: legacy bytes for ctrl+shift+s/r; window-only keys must not run their command from legacy bytes.
  - mode_tests: hint text, space test, Tab test; `project()` uses the window keyboard.
  - dialog_tests palette key column; slash_tests (space space → f1 for the slash window); palette snapshot.

## Commands (final; full logs in `.ai-dev-team/workspace/qa-artifacts/T8/`)
- `env -u BROWSER run-heavy.sh cargo test -p vr-ide --lib -j 4` → `test result: ok. 1199 passed; 0 failed; 7 ignored` (vr-ide-lib.log; the two BROWSER ai_tests pass with `env -u BROWSER`)
- `cargo test -p vr-window input` → `test result: ok. 22 passed; 0 failed`
- `cargo clippy -p vr-ide --all-targets --no-default-features -- -D warnings` → `Finished`, no warnings (clippy-nodef.log)
- `cargo test -p vr-config` → `test result: ok. 17 passed`, `ok. 29 passed`, `ok. 8 passed` (after updating its KEYSET_V2 / REMOVED_V2 / KNOWN / "commands without a key" lists)
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → exit 0, `Finished`, no warnings (guard.log)

## Doc changes needed (T4; I edited no docs)
- README: drop the claim that every default key works without the kitty protocol. ctrl+shift+s, ctrl+shift+r and ctrl+i do not reach a legacy terminal; in --tui run them from f1 (Search / Replace in Workspace Folder, Enter Edit Mode). The startup notice says so.
- docs/keymap.md:
  - key table: ctrl+r is editor-only (also the project box); ctrl+shift+s / ctrl+shift+r rows; ctrl+i = edit mode; read mode space space = Go to File; space i removed.
  - ctrl+n folder rule (active file's folder → explorer folder → active root); ctrl+w / ctrl+n by focus.
  - the USER-5 paragraph (line 5: "ctrl with a letter, or an F key …") rewritten to the window rule.
  - the `"ctrl+t" = "search.project"` example is still valid.
- Hints/notices naming "space i" / "space space: commands" in docs and the welcome text, if any (code has none left: `grep -rn "space i" crates` finds only comments and tests that say "no longer").

## Open points for the leader
- `file.goto` now has ctrl+p plus the built-in space space. The built-in is not a keymap key, the same as space space + f1 before. Remove ctrl+p if "one key per command" should cover built-ins too.
- ctrl+n in the explorer keeps File / Folder (see above).
- The add_workspace key is not moved (see above).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| folder-scoped search/replace box | search.rs `open_folder`, `set_folder` | reused `open_folder` |
| zero-folder notice | `App::needs_folder` | reused |
| active root rule | `Workspace::root_of`, `App::active_root` | reused |
| name prompt in a folder | explorer.rs `prompt_new_in`, `target_dir` | reused |
| legacy reachability | event_loop.rs `legacy_unreachable` | extended (ctrl+i/m) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only key layer + listed commands; app_workspace.rs, workspace.rs, docs untouched (git status) |
| BASE-2 | pass | command names kept; two new commands named after the existing search.* convention |
| BASE-3 | pass | context_keys_tests red 11/15 before code (Progress); vr-window guard test red by mutation |
| BASE-4 | pass | Commands section + logs |
| BASE-5 | pass | vr-ide lib through run-heavy.sh; nothing left running |
| BASE-6 | pass | English, why-comments |
| BASE-7 | pass | no commit |
| BASE-8 | n-a | no dependency |
| BASE-9 | n-a | no input boundary added; replace scope still confined by `in_workspace` |
| BASE-10 | pass | related set (vr-ide lib, vr-config, vr-window input); no workspace-wide test run |
| BASE-11 | pass | only a fast-forward of my own worktree; no stash/checkout/restore |
| BASE-13 | pass | removed only my own .snap.new artifact |
| BASE-14 | pass | long runs as background tasks; no polling |
| BASE-15 | pass | no process stopped |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | notes created at start with progress lines |
| BASE-20 | pass | "space i"/builtin_key/ctrl+r references grepped across crates and tests before removal |
| BASE-23 | pass | keys via window-shaped events and via legacy bytes (every_keyset_v2...), commands via palette names |
| BASE-24 | pass | no git add/commit |
| BASE-25 | pass | guard exit 0 (guard.log) |
| BASE-26..31,33,34,37,39..44,46..50 | n-a | no rewrite, shared data, third-party code, browser, containers, schema, outward writes, credentials, fakes, runtime defect or verifier role |
| BASE-32 | pass | D22, D24 (no TUI fallback key), D28, D29, D30 kept |
| BASE-35 | pass | USER-5 rewrite: one key per command, desktop keys excluded, --tui via f1 (default_keymap_obeys_user_5) |
| BASE-38 | pass | rustfmt run only on changed files |
| BASE-45 | pass | AC-14/15 texts in spec |
| BASE-51 | pass | key.rs mutation from copy, restored, cmp identical |
| COST-1 | pass | heavy run via run-heavy.sh |
| COST-2,4 | pass | own tests only, no full suite |
| COST-3 | pass | no sleep/polling |
| COST-5,6,7,11,14,17-21 | n-a | no browser/server/sweep/e2e/CI/goldens merge/qc |
| COST-8 | pass | batched edits (slipped to many turns; leader notified at ~199) |
| COST-9 | pass | nothing left running |
| COST-10 | pass | every test file naming a changed helper (space_i) ran in the vr-ide lib run |
| COST-13 | pass | scratch in qa-artifacts/T8 and scratchpad |
| COST-15 | pass | palette snapshot regenerated once after code was final |
| COST-16 | pass | full logs in qa-artifacts/T8 |

## Quick pass 1
- Finding 1 (the search.rs module doc said ctrl+r is a global project-replace key): fixed. The doc now names the global keys ctrl+h, ctrl+shift+s / ctrl+shift+r, f1, and the box's editor keys (`BOX_COMMANDS`: ctrl+f, f4 / shift+f4, ctrl+r for the replace row). (The D44 addendum below then changes ctrl+shift+s to ctrl+shift+f there.)
- Finding 2 (the all-folders branch of open_workspace_folder cleared the results without searching the kept query again): fixed. New `open_scope(app, Option<PathBuf>, replace)` holds the replacing guard, set_folder, open_project, the query-field focus and `start` when the pattern is non-empty. `open_folder` and `open_workspace_folder` both call it, so the two branches can no longer drift apart.
- Test (red first): `context_keys_tests::a_kept_query_is_searched_again_over_every_folder`. Before the fix it FAILED with `the kept query runs again: left: None right: Some("needle")`.
- Related: `env -u BROWSER cargo test -p vr-ide --lib -- context_keys_tests:: search_tests::` → `test result: ok. 50 passed; 0 failed` (qa-artifacts/T8/qp1-related.log).
- Guard → exit 0, `Finished`, no warnings (qa-artifacts/T8/qp1-guard.log).
- Compliance rows touched: BASE-3 pass (red first), BASE-10 pass (related tests only), BASE-25 pass.

## Scope addendum (D44)
- ctrl+f / ctrl+r in the editor already did exactly "find / replace in the open file" (`[editor]` find.open File scope, find.replace_open in-file replace row). No change; pinned by `ctrl_f_finds_in_the_open_file` and `ctrl_r_is_the_in_file_replace_only` (which now also asserts the replace row). ctrl+r still opens the replace row in the project box (`BOX_COMMANDS`).
- Workspace content search moved from ctrl+shift+s to ctrl+shift+f. ctrl+shift+r stays Replace in Workspace Folder.
- ctrl+shift+s = file.save_as (global like ctrl+s), reusing the existing Save As command and prompt (`DialogAction::SaveAs`; also `/save`'s path). No new code; only the keymap binding. Save As is no longer a palette-only command.
- --tui startup notice now lists ctrl+shift+f, ctrl+shift+r, ctrl+shift+s, ctrl+i (`legacy_terminal_notice_lists_only_unreachable_user_keys` asserts exactly these four).
- Hints: the read-mode hint is unchanged. Palette key column: Save As shows ctrl+shift+s and Search in Workspace Folder shows ctrl+shift+f (snapshot regenerated once).

| Context | Key | Before (T8) | After (D44) |
|---|---|---|---|
| editor | ctrl+f | find.open (find in the open file) | unchanged |
| editor | ctrl+r | find.replace_open (replace in the open file; also the project box) | unchanged |
| global | ctrl+shift+f | — | search.workspace_folder |
| global | ctrl+shift+s | search.workspace_folder | file.save_as |
| global | ctrl+shift+r | search.replace_workspace_folder | unchanged |
| global | ctrl+s | file.save | unchanged |

- Files:
  - code: crates/vr-config/defaults/keymap.toml (bindings + header comment), comment-only edits in crates/vr-ide/src/commands/search.rs and crates/vr-ide/src/app.rs.
  - tests: crates/vr-ide/src/context_keys_tests.rs, crates/vr-ide/src/app_tests.rs (KEYSET_V2, WINDOW_ONLY, legacy bytes for ctrl+shift+f = 0x06, notice test), crates/vr-ide/src/event_loop.rs (test), crates/vr-ide/src/dialog_tests.rs, crates/vr-window/src/input/key/tests.rs (ctrl+shift+f rows), crates/vr-config/tests/config.rs.
  - snapshot: crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_palette_80x24.snap.
- Red first: before the keymap change the touched vr-ide sets ran `FAILED. 86 passed; 10 failed` (ctrl_shift_s_is_save_as, the search tests on ctrl+shift+f, the keyset tables, the palette column), and vr-config `defaults_load_without_user_file` FAILED. The vr-window rows passed on unchanged code: the translation is generic, so the new rows only guard it.
- Green:
  - `env -u BROWSER cargo test -p vr-ide --lib -- context_keys_tests:: app_tests:: event_loop:: dialog_tests:: mode_tests:: search_tests:: slash_tests:: ui::tests::render_palette` → 216 passed, plus render_palette after its single regeneration (`ok. 1 passed`) (qa-artifacts/T8/d44-related.log).
  - `cargo test -p vr-window input` → `ok. 22 passed`.
  - `cargo test -p vr-config` → `ok. 17`, `ok. 29`, `ok. 8 passed`.
- Guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → exit 0, no warnings (qa-artifacts/T8/d44-guard.log).
- Doc changes for T4, adding to the list above: ctrl+shift+f (not ctrl+shift+s) is workspace search; ctrl+shift+s is Save As; the --tui window-only list is ctrl+shift+f, ctrl+shift+r, ctrl+shift+s, ctrl+i.
- Compliance rows touched: BASE-3 pass (red first), BASE-10 pass (related sets only), BASE-16 pass (reused file.save_as), BASE-25 pass (guard exit 0), BASE-32 pass (D44 honoured, D22's ctrl+shift+r kept), COST-15 pass (snapshot regenerated once). Nothing left running.
