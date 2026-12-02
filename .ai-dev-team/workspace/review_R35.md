# Review R35: guard completion (strict place audit + same-path sweep)

Reviewer: dev-team reviewer (read-only). Branch team/r35 at 2870247 (master merged), worktree .claude/worktrees/r35.
Rules: AC-R17, AC-R20, SEC-R8, SEC-R9.

## Verdict: APPROVED_WITH_NITS

No blocker and no high finding. The audit is strict within its pattern list. Every marker I checked is honest. The three fixes are correct and I found no sibling call site with the same bug. The sweep runs the full registry, every slash command and every explorer action in both layouts. The findings below harden what is there. They do not block the merge.

## Tests (run by the reviewer, run-heavy.sh, CARGO_TARGET_DIR=<wt>/target-rev, deleted afterwards)
- `cargo test -p vr-ide --lib -- place_audit`: 16 passed, 0 failed.
- `cargo test -p vr-ide --test remote_guard`: 11 passed, 0 failed (116.7 s).
- `git merge-tree --write-tree master HEAD`: clean (exit 0, tree 4201b42).

## What was checked
- **Strictness.** No allow-by-default path is left in the scanner. A line is allowed only through LOCAL_STATE, a marker counted exactly in MARKED, or DEFERRED (now empty). Hiding imports are refused even when marked. An unmarked hit on a PATTERNS entry fails `place_audit_every_audited_line_is_marked`. Every `*_tests.rs` module is declared under `#[cfg(test)]` (checked all of them, including ui/mod.rs's nested `mod tests`). Gaps: see F1 and F4.
- **Markers.** I checked 26 of the 70 against their callers:
  - ai/mod.rs: start_folder, roots_changed, share_history, ask_remove_account
  - ai/picker.rs: store_stamp
  - ai/restore.rs: workspace_root, which runs only from main at start-up
  - ai/review.rs: docs_on
  - ai/spawn.rs: resolve
  - app.rs: Watcher::new, and the root-lost metadata call
  - app_workspace.rs: the three /ws save markers. WORKSPACE_FILE is LocalOnly.
  - completion.rs: ssh_base
  - explorer.rs: really_in_another_root, below_root_of, check_tab_free, not_shown_reason, folder_under_cursor, report_leftovers, Tree::new
  - file.rs: answer_save_as, location. is_own_path returns before it in a remote window.
  - search.rs: search_roots, in_workspace, canon. canon is reached from before_tab_opens only on local paths; open_path returns earlier for a remote window.
  - slash.rs: DirListing::read (via read_listing), in_accounts, open_user_file. /config is LocalOnly and the path is the config dir.
  - ssh.rs: start. PLAIN_SSH is LocalOnly, and reconnect only reaches existing ssh tabs, which the switch closes.
  - terminal.rs: foreground_name, new_tab_dir (both callers return earlier for a remote window), spawn_here (spawn_sized refuses a remote window; the link login runs in the state folder)
  - folder_picker.rs: read_folders. Its only callers are add_workspace_action (LOCAL_FOLDER guard) and ai add_folder (fixed).
  - git.rs: discover_with. vr-git is fenced and sync_place binds the server first.
  - workspace.rs: Root::missing (refresh_root_info branches on is_remote), from_folder_or_file and check_folder (open_folder_or_workspace / add_root_checked branch first), real

  All 26 are honest. Several are guarded only by a caller far away (F3).
- **ai/changes.rs on LOCAL_STATE: justified.**
  - `review::start`, the only place a tracker starts, is reached only after `spawn_kind` returns on its remote branch (ai/mod.rs:933).
  - `own_save` iterates only over sessions with `changes: Some`.
  - ai.changes, ai.keep and ai.revert are LocalOnly.
  - `switch_workspace` calls `close_sessions()` before `remote::take_place`, so no local tracker survives into a remote window.
  - The runtime check (`session.changes.is_none()` after the remote AI start) is in the sweep.
- **Sweep coverage.**
  - `registry::all_commands()` gives 91 commands. Each runs 3 times (no argument, a path, tab + cursor) in the Plain layout and again in the Home layout.
  - `SLASH_COMMANDS` gives 36 commands, matching the 36 SLASH rows. Each runs with several arguments, with and without a tab, in both layouts.
  - Explorer: every item of the right-click menu maps to a registered command, and each action is also driven through its dialog. Enter and expand are tested. There is no drag action.
  - The palette lists the same registry.
  - The HOME-overlap variant runs the full command and slash sweeps. Gaps: F2 and F5.
- **AC-R20 session test: sound for session.toml.** It checks that roots, tabs, expanded folders, terminal folders and AI sessions are empty, that the folder appears once and only in `[remote]`, and that a restart is local with an empty workspace and the recent remote row. The AC also names recent files and recent workspaces; the test does not check those (F6).
- **The three fixes.**
  - /save-as (slash.rs:1016) now skips the local `is_dir` in a remote window and hands over to `answer_save_as`, which takes the remote branch.
  - ssh_found (completion.rs:536) returns before canonicalizing.
  - ai add_folder (ai/mod.rs:1332) now switches on `is_remote()`, not on `server_fs()`.
  - I found no sibling with the same pattern:
    - The other `server_fs()` users (workspace add_folder and open, add_server_root, lifecycle) fail closed: they fall back to `/ws add`, then to `no_server`.
    - Path completion reads only through `read_listing`, which is guarded.
    - Every other `FolderPicker::new` goes through `open_folder_picker`.

## Findings

1. **Medium (SEC-R8 strictness).** place_audit_tests.rs:16 (PATTERNS) lists the std calls plus a few lower-crate entry points. Several other local-disk entry points of the lower crates are not patterns, so a new unmarked call to one of them in a remote path would pass the audit:
   - `vr_fs::FileIndex::build_roots` (app.rs:2154)
   - `vr_search::plan_replace_roots` and `apply_replace` (search.rs:1214, 1688)
   - `Document::reload`, `save_as`, `save_as_seen` (file.rs:492/494/723, app.rs:2064, app_workspace.rs:968)
   - `LocalFs` (explorer.rs:257)
   - a local `Watcher`'s `.watch(` (app.rs:646/937/995)
   - Path methods that stat: `.read_link()`, `.try_exists()`, `.is_symlink()` on a Path

   Today these are either guarded or fenced at run time (vr-core watch/document, vr-fs file_index/tree, vr-search). So the claim "a new unmarked local call fails the audit" holds only for the listed patterns; for the rest the protection is the fence plus the sweep. The current call sites are safe. For example, the `doc.reload()` in `after_disk_check` is reachable from place_jobs only with `ChangedOnDisk` on a modified buffer, which skips the reload.
   Fix: add `FileIndex::build`, `plan_replace`, `apply_replace`, `.reload()`, `.save_as`, `LocalFs`, `.read_link()`, `.try_exists()` to PATTERNS and mark the existing lines. Or state in the module doc that fenced lower-crate entry points are covered by the fence and not by the audit, and list them.

2. **Low (AC-R17 HOME overlap).** tests/remote_guard.rs, `Sweep::overlap` (around line 770). In the Home layout vr-ide's own folders are left out of the decoy snapshot. `overlap()` compares only local files whose path the server also holds, so a write meant for the server that lands only locally is invisible to the generic check. Examples: a new file under `.config/vr-ide` or `.local/state/vr-ide` created on this disk instead of the server. Only the three hand-written asserts (probe.txt, copied.txt, notes.txt) catch this, and those cover 3 steps, not the 2×(91×3 + slash) sweep steps.
   Fix: snapshot the own folders and report any new local name that the server also gained during the step. Or, at a minimum, report new local names under the own folders that are not known vr-ide state files (session.toml, recent lists, logs, recovery).

3. **Low (defense in depth, SEC-R8).** Several `guarded` markers rely on a check in a far-away caller, and the guarded function is `pub` with no place check of its own:
   - `App::open_folder_picker` (app_workspace.rs:98) reaches `read_folders`. Its std::fs calls are unfenced.
   - `App::open_workspace_from` (app_workspace.rs:629) and `slash::open_recent_workspace` reach `Workspace::from_paths` → `real()` → canonicalize, also unfenced. Their callers are guarded today by RECENT_WORKSPACES at app.rs:1896 and in place_table.
   - `terminal::new_tab_dir`
   - `slash::in_accounts`

   A future caller would get a local read on a server path with no run-time backstop.
   Fix: return early with `is_remote()` (or `place_allows(LOCAL_FOLDER / RECENT_WORKSPACES)`) inside `open_folder_picker`, `open_workspace_from` and `open_recent_workspace`, so each marker's reason is local to its function.

4. **Low (scanner).** place_audit_tests.rs `is_test_file`: any file named `*_tests.rs`, `tests.rs` or under a `tests/` directory is skipped without checking that it is compiled only under `#[cfg(test)]`. A production module given such a name would escape the audit. All current ones are cfg(test) (checked).
   Fix: a test that every `mod <x>tests;` declaration (and every `#[path]` to such a file) sits under `#[cfg(test)]`.

5. **Low (sweep alarms).** tests/remote_guard.rs `ALLOWED_PROGRAMS` (line 64) and `Sweep::alarms`: `ssh` and `curl` pass without any check of their folder or arguments. A local ssh started with the decoy (the server path) as its folder would not be flagged.
   Fix: for an allowed program, also require that its cwd is not under the decoy's real folder (`LOCAL-ONLY-shop`, or HOME except the own folders).

6. **Low (AC-R20 test).** tests/remote_guard.rs:1409 checks session.toml but not the other stores the AC names: recent files (`recent_files_file`) and recent workspaces. The guard is at the source (`remember_recent` returns for a remote window at app.rs:826), but the AC test does not prove it.
   Fix: after the remote window's steps, assert that `app.recent` is empty and that the recent-files and recent-workspaces files do not contain the server folder.

7. **Low (sweep arguments).** tests/remote_guard.rs `sweep_slash`: the `_` argument set (`""`, `"1"`, path) never reaches the argument-dependent rules of `place_table::slash`: `/ai usage`, `/ai autoswitch on`, `/ai <tool> @acct` (AI_ACCOUNTS, LocalOnly) and `/ai rename x`. `Choice` takes only the first choice.
   Fix: add `/ai usage`, `/ai autoswitch on` and `/ai claude @x` with the AI_ACCOUNTS notice expected.

8. **Info.** `Sweep::finish` waits at most 5 s for new threads. A thread still running after that is silently accepted.
   Fix: report the thread names still alive at the cap, as a warning line or a failure.

9. **Info.** `report_leftovers` (explorer.rs:2461) keys on `app.explorer.is_remote()` (the explorer's fs kind) rather than `app.is_remote()`. This is correct because `attach()` runs before both callers, but it is the only marker that does not key on the window's place. Prefer `app.is_remote()`.

10. **Info.** `/save-as ~/x` in a remote window expands `~` from the local `HOME` (slash.rs:757 `expand_home`) and sends that as a server path. This is not a local read, so not SEC-R8, but the target is likely the wrong one. Consider expanding with the server home (`remote().info().home`) in a remote window, for R31.

## Counts
Blocker 0, High 0, Medium 1, Low 6, Info 3.
