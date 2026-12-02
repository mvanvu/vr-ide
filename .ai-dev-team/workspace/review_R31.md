# Review R31: fixes from review R35 and QC (audit widening, far-caller guards, sweep gaps, wording)

Reviewer: dev-team reviewer (read-only). Branch team/r31 at 7ab4bd7 (master 659bbbf merged), worktree .claude/worktrees/r31.
Rules: SEC-R8, AC-R17, AC-R20, i18n.

## Verdict: APPROVED_WITH_NITS

No blocker, no high and no medium finding. R35 M1 and F1–F7 are each addressed. Every marker I checked is honest. The new guards refuse before any local call. Local windows keep their old behaviour. The findings below are hardening only.

## Tests (run by the reviewer, run-heavy.sh, CARGO_TARGET_DIR=<wt>/target-rev, deleted afterwards)
- `cargo test -p vr-ide --lib -- place_audit`: 19 passed, 0 failed.
- `cargo test -p vr-ide --test remote_guard`: 11 passed, 0 failed (116.8 s).
- `git merge-tree --write-tree master HEAD`: clean (exit 0, tree d0eb044).
  - Master moved to ec59150 (P2-10) after the branch merged master.
  - Those new commits change only assets/team files and touch no Rust source, so the audit result still holds.

## What was checked
- **Markers.** I checked 27 of the new or changed markers against their code paths. All 27 are honest. A line that can receive a server path is guarded, or it goes through the server's object:
  - **app.rs: watches**
    - The local_docs watch: the slice is empty in a remote window.
    - The ensure_place_watcher watch: it uses `self.fs().watcher` and runs only in a remote window.
    - The watch_dir, add_doc and rewatch watches: `ws_watcher` returns `place_watcher`, or None, in a remote window. It never returns the local watcher.
  - **app.rs: the other calls**
    - after_disk_check `doc.reload()`: the new remote branch runs before it. `reload_remote` never calls after_disk_check again, so there is no recursion.
    - `FileIndex::build_roots`: `remote()` is Some exactly when `is_remote()` is true.
  - **app_workspace.rs:** the four save_workspace markers (symlink_metadata, two canonicalize calls, save_as_seen) all come after the new is_remote check at the top.
  - **commands/explorer.rs**
    - `LocalFs::new`: it runs in App construction (app.rs:308), which is always local, and `attach` swaps the fs.
    - report_leftovers `read_dir`.
  - **commands/file.rs:** save_as_seen and save_as (after the new top check), and reload_doc `reload()` (after its remote return).
  - **commands/search.rs:** plan_replace_roots and apply_replace. Both run inside closures created after the new REPLACE_FILES checks.
  - **commands/slash.rs:** the two canonicalize calls in in_accounts.
  - **commands/terminal.rs:** the two is_dir calls in new_tab_dir.
  - **git.rs:** three watch / watch_dir lines (git_watcher uses `git.server`'s fs).
  - **ai/board_tab.rs:** `s.reload()`. Its only callers are show and poll, and both now refuse a remote window.
- **The new guards.**
  - Every new check runs before any local call.
  - Notices:
    - open_folder_picker, open_workspace_from and open_recent_workspace go through `place_allows`, which shows the notice.
    - save_as_doc and save_workspace return the translated not_available text as their error.
  - Silent refusals:
    - board_tab::show / poll, in_accounts and new_tab_dir refuse without a notice.
    - This is acceptable: the place table refuses team.board and team.agent with a notice before show runs, and the other two are helpers.
  - Server pickers are not affected: `server_picker` uses `show_folder_picker`, not `open_folder_picker`, and ai add_folder takes the server branch first.
  - No double notice: add_workspace_action and the welcome Recent click return before the inner check.
- **Local windows.** I found no behaviour change:
  - `place_allows` returns true in a local window.
  - The report_leftovers condition is the old one ORed with a test that is false in a local window.
  - The start_watcher refactor keeps `set_own_writes` before the path check.
  - The picker shows "Add" only for AddFolder and AiAddFolder. In a local window those appear only in the AI add-folder flow; Add Folder there still prefills `/ws add`.
- **LOCAL_STATE `orch/accounts.rs`: justified.**
  - Its one non-test fs line (518, `symlink_metadata`) checks an account folder under the local state dir (`acc::path_of(&cfg.state, …)`).
  - The module is driven only by the orchestrator runtime, which is LOCAL_STATE and refuses remote windows (SEC-O13).
  - The `OTHER_MEANING` entry for `.reload()` under `orch/` covers only `BoardStore::reload` (orch/lifecycle.rs). It is scoped by prefix and has a test.
- **Sweep extensions.**
  - F3: `/ai usage`, `/ai autoswitch on`, `/ai claude @x` and `/ai rename x` go through `slash_line`. Each also asserts its LocalOnly status.
  - F4: the cwd check covers both the spy log and /proc children, and its self-test uses the decoy and decoy/src.
  - F1: the own folders are snapshotted, and the stray.txt self-test is reported.
  - F2: the session test really opens a tab on the server's a.txt, so the recent-files assert is not vacuous.
  - F6: `module_files` walks `#[path]` and inline modules. The test requires more than 40 test modules plus named anchors.
- **i18n.** `picker.add` and the two `place.f_team_*` keys exist in both en and vi. `not_available` maps both team features. The new test checks every LocalOnly feature for a vi name.

## Findings

1. **Low (SEC-R8, defense in depth).** In commands/file.rs:348–369 (`answer_replace`), the new refusal in `save_as_doc` returns `Failed`. `answer_replace` then calls `reopen_replace`, which calls `take_version`, which calls `DiskVersion::of_path(target)` (file.rs:389). That is a local stat of the path, and it reopens the local Replace prompt.
   - This is unreachable today: `DialogAction::ReplaceFile` is a local-window dialog, take_place clears the dialog (place.rs:243), and a remote window uses `RemoteReplace`.
   - Even so, the refusal path now leads into a local call. `keep_mine` (file.rs:683, `save_overwrite_seen`) is in the same position.
   - Fix: return early on `app.is_remote()` at the top of `answer_replace` and `keep_mine`, with the not_available notice. Alternatively, handle a remote `Failed` without calling `reopen_replace`.

2. **Low (audit strictness, what remains of R35 M1).** Several vr-core entry points that are as local as `save_as` / `reload` are still not patterns. The module doc's wording ("internals below the entry points") does not cover them, because they are entry points themselves:
   - `DiskVersion::of_path`: app_workspace.rs:973/995, workspace.rs:205, file.rs:389
   - `.save_overwrite_seen`: file.rs:683
   - `.check_disk()`: app.rs:2038
   - `.disk_version()`: file.rs:398
   - `doc.save()`: file.rs:82

   All current call sites are safe: they run after a remote return or a new guard, or only from a local-only dialog, and vr-core fences each of them at run time.
   Fix: add `DiskVersion::of_path`, `.save_overwrite`, `.check_disk()` and `.disk_version()` to PATTERNS and mark the lines. `doc.save()` is too generic to be a pattern, so name it in the module doc. Otherwise, list these calls in the module doc by name.

3. **Info (scanner).** Some forms still escape the new patterns:
   - The UFCS form (`Document::reload(&mut d)`, `vr_core::Document::save_as(&mut d, p)`) does not match `.reload()` / `.save_as`.
   - A renaming import of a lower-crate function (`use vr_search::apply_replace as ar;`) is not refused the way std imports are.

   Fix: add `Document::reload` and `Document::save` to PATTERNS, and extend the hiding-import check to the new names.

4. **Info (i18n robustness).** app_workspace.rs:944–947 hard-codes "Saving a workspace file", which duplicates `place_table::WORKSPACE_FILE`. If that constant is renamed, the vi mapping in `not_available` silently falls back to English.
   Fix: take the feature string from `place_table::WORKSPACE_FILE`, matching `Where::LocalOnly(f)`.

5. **Info (test coverage).** `place_far_caller_guards_hold_in_a_remote_window` covers the picker, both recent-workspace entry points, in_accounts, save_workspace, save_as_doc, search `apply` and board_tab::show. It does not cover:
   - `terminal::new_tab_dir` (it should return the active root with no stat)
   - `build_preview`
   - `board_tab::poll` dropping a view left over from before the window became remote
   - the new remote branch of `after_disk_check`

   Fix: add asserts for these four.

6. **Info (F1 sweep).** The `OWN_STATE` whitelist reports only new names whose first component is not on the list. A change to an existing local own file that the server does not hold is still not reported. If a step ever leaves an atomic-write temp file (`.recent.<pid>-<n>.tmp`) or a `recovery/` file behind, the check would flag it, which could make the test flaky. Neither happened in the passing run.
   Fix: none needed now. If it flakes, add the temp-file pattern and `recovery` to the list, with a comment.

## Counts
Blocker 0, High 0, Medium 0, Low 2, Info 4.
