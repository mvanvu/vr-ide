# P5-C Phase 5 correctness findings (C-1 quit during cleanup, C-2 re-check watches on root change, C-3 parent notice once)
Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/p5c (branch team/p5c from 2a9df9e). Mode: fix. Side: be.

## Progress
- start: notes created; reading Q1, BUG-W1, DC6 notes and code.
- read: Q1, BUG-W1, DC6 notes; commands/app.rs quit, terminal.rs running_message, event_loop.rs exit_with, commands/cleanup.rs, reload.rs (reload goes through ide.reload -> commands/app.rs reload_ide; slash /reload too), git.rs set_roots/watch_repo/sync_places, place_audit patterns.
- finding check C-2: replace_nested of the repo top drops the sub root's entry (drop_unused_repos) and re-discovers it, so that exact path already re-watches; the kept-entry case is a linked worktree (or separate git dir) whose .git folder becomes (or stops being) a folder of the place. Test uses that.
- C-1 code: commands/cleanup.rs running/EXIT_WAIT/shutdown_within; event_loop.rs exit_with stop early + bounded join + stderr note; terminal.rs running_message names the run; commands/app.rs reload_ide refuses during a run; i18n quit.cleanup_* (5) + reload.cleanup_running en/vi.
- C-2/C-3 code: git.rs watch_repo(before) re-check from set_roots for a server git, parent_noticed carried in sync_places; tests in cleanup_tests.rs (2) and remote_git_tests.rs (2); rustfmt on 7 changed .rs files rc=0.
- check: one queued cargo check --workspace --all-targets: exit 0, 0 warnings, 0 errors.

## Files changed
- crates/vr-ide/src/commands/cleanup.rs (stop/join API only: `running`, `EXIT_WAIT`, `shutdown_within`; Drop comment)
- crates/vr-ide/src/commands/app.rs (`reload_ide` refusal)
- crates/vr-ide/src/commands/terminal.rs (`running_message` text only)
- crates/vr-ide/src/event_loop.rs (`exit_with`)
- crates/vr-ide/src/git.rs
- crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/vi.toml (new keys: quit.cleanup_running, quit.cleanup_stopping, quit.cleanup_stopped, quit.cleanup_no_result, quit.cleanup_unfinished, reload.cleanup_running; no new git keys)
- crates/vr-ide/src/commands/cleanup_tests.rs, crates/vr-ide/src/remote_git_tests.rs (tests)
Not touched: remote/forget.rs, remote_forget_tests.rs, cleanup/log.rs, cleanup/mod.rs, reload.rs, places.rs.

## C-1 quit / reload during a running Disk Cleanup
Fix:
- `commands/cleanup.rs`: `running(app)` = the view (shown, or hidden because an SSH place is active) is in `Phase::Running`. `EXIT_WAIT` = `prio::TERM_GRACE` + 2 s (5 s). `shutdown_within(app, bound)`: when a run goes, sets Stop, waits up to `bound` for the worker (10 ms steps), joins it, moves its last messages into the view (`apply_to`), and pushes `quit.cleanup_stopped` ("Quit stopped Disk Cleanup. <the run summary: removed i of n …, (f failed, k not run); details in <log>>") to `exit_messages`. A worker that has not ended by then: `quit.cleanup_unfinished` naming the cleanup folder; the worker goes back into the view so Drop still sees its stop flag. A scan is not waited for (read-only, as before).
- `commands/terminal.rs` `running_message`: adds `quit.cleanup_running` ("Disk Cleanup is removing files; quitting stops it and waits for its results.") when `cleanup::running`. That text is shared by the terminals-only question and the one Quit question with unsaved files (D199), so ctrl+q, `/q`, `/q!` and window close all ask exactly one question; Quit anyway keeps the one-shot `quit_confirmed` behaviour.
- `event_loop.rs` `exit_with`: after the recovery write, `cleanup::stop` (the child gets TERM while the terminals end); after the replace's wait, the stderr note `quit.cleanup_stopping` and `cleanup::shutdown_within(app, EXIT_WAIT)`, before the exit messages are printed. Covers every exit path (quit, SIGTERM, window close).
- `ide.reload` (D116, checked): reload asks nothing and set `app.quit` directly (reload.rs `request_with`), so a run would have been stopped with no question. `commands/app.rs` `reload_ide` (the only entry: palette and `/reload` both run `ide.reload`) now refuses during a run with the warning `reload.cleanup_running` ("Cannot reload while Disk Cleanup removes files; press s in its view to stop it first"), like the existing `reload.replace_running`. Decision taken by code; the key sits in `[reload]` next to `replace_running` (deviation from "new quit keys": reload's own section).

Tests (commands/cleanup_tests.rs):
- `cleanup_view_quit_during_a_run_names_it_once_and_stops_it_with_its_log`: held run (docker fake holds until Stop). ctrl+q with the view shown -> one `QuitTerminals` dialog whose message contains `quit.cleanup_running`; Cancel -> no quit, still Running. SSH place made active (view hidden) -> ctrl+q -> same dialog naming the run; Quit anyway -> `app.quit`, no second dialog, still Running. `event_loop::exit(..)` -> returns within `EXIT_WAIT`, nothing of the projects fake cleaned, the log holds `view: result 1/2: Stopped`, `view: result 2/2: Stopped`, `view: run ends`, and `exit_messages` holds `quit.cleanup_stopped` with a summary.
  Fails on the old code (by reading): `running_message` names only terminals and AI sessions, so with none of them `quit()` sets `app.quit = true` with no dialog -> `expect("the quit question")` panics. Even past that, the old `exit_with` never stops or waits for the worker, so the log lines and the exit message are missing.
- `cleanup_view_reload_during_a_run_is_refused_and_the_run_goes_on`: `ide.reload` during the run -> no quit, `app.reload` None, warning `reload.cleanup_running`, still Running; Stop then Done.
  Fails on the old code: `reload_ide` goes straight to `reload::request`; the key does not exist and the warning is never given (the test window has no state folder, so the old path gives `reload.no_state` instead).

## C-2 kept repo not re-checked when a server place's folders change
Fix (git.rs): `watch_repo(git, e, before: Option<&[PathBuf]>)`. It first takes off the repo's held watches that are no longer `watchable` (unwatch_dir / unwatch, no new watch call). It then gives the parent info (once, see C-3). With `before` set it asks only the paths that were not below a folder before, so a held watch stays and a reachable path whose watch failed is not asked or warned again. `set_roots` captures the folder list before the change. For a server git (`git.server.is_some()`) whose folders changed, it calls `watch_repo(.., Some(before))` on every kept repo after `drop_unused_repos`. LOCAL's git is unchanged (`watchable` is always true for it, and the re-check does not run for it). place_audit: no `.watch(` / `.watch_dir(` call added or moved; the two `// place: guarded` lines in watch_repo are still right above their calls (git.rs: guarded 9, local-state 2, own-place 6 unchanged).
Note on the finding's example: `/ws add` of the repo top while its sub-folder is a folder is a nested replace (`replace_nested`). That drops the sub root's repo entry in `drop_unused_repos` and finds the repo again, so the new entry is watched by the old code too. A kept entry whose watchability changes is a repo whose git dirs lie in another folder of the place: a linked worktree whose main repo folder is added or removed, or a `--separate-git-dir` repo. The test uses a worktree.
Test (remote_git_tests.rs) `remote_git_worktree_git_dirs_follow_the_places_folders`: server main repo `<base>/repo`, linked worktree `<base>/wt` (branch wtb), SSH place on `wt`. At first no watch on `.git/worktrees/wt`. After the main repo folder is added to the place (helper root opened, `ws.add_checked`), it waits until the place's git watches `…/.git/worktrees/wt` (only the worktree's repo watches that path) and asserts `.git` and `.git/refs` are watched. After that folder is removed again, `watched_git_paths()` becomes empty and no "cannot watch" warning is given.
Fails on the old code (by reading): the worktree's `RepoEntry` is kept across the folder change (its root stays in Repo state), and `watch_repo` ran only in `add_repo`, so `.git/worktrees/wt` is never watched -> the wait "the worktree's git dir watched" times out.

## C-3 parent_not_watched repeated on every reconnect
Fix (git.rs): `GitState.parent_noticed: HashSet<PathBuf>` (repo workdirs already named). `watch_repo` pushes the info only when `parent_noticed.insert(workdir)` is new. `sync_places` carries the set to the place's git made again in both rebuild arms: a new or replaced live link, and a lost link. Those are the only places a place's `GitState` is replaced. Deviation from "on the SshWorkspace": the set lives on the place's git and is carried over in sync_places, so places.rs (not on this task's file list) is untouched. The effect is the same: it lasts as long as the place slot, and a place that goes takes it along.
Test (remote_git_tests.rs) `remote_git_parent_repo_info_is_not_repeated_on_a_reconnect`: SSH place on `<srv repo>/ssub`. It waits for one Info `git.parent_not_watched` and the branch, then clears the notices and gives the place a new link (a new in-process helper, same folder; the pattern of `remote_git_place_rebinds_when_its_link_is_replaced`). It waits until the branch has come through the new link and ticks. The Info count is 0.
Fails on the old code (by reading): the rebuilt `GitState` makes a new `RepoEntry` -> `add_repo` -> `watch_repo` pushes the info again in the tick that drains the discovery, before the Head answer, so the count is 1.

## Tests for the gate
- commands/cleanup_tests.rs: `cleanup_view_quit_during_a_run_names_it_once_and_stops_it_with_its_log`, `cleanup_view_reload_during_a_run_is_refused_and_the_run_goes_on`
- remote_git_tests.rs: `remote_git_worktree_git_dirs_follow_the_places_folders`, `remote_git_parent_repo_info_is_not_repeated_on_a_reconnect`
- Related existing tests to run with them: `cleanup_view_stop_ends_the_run_and_starts_nothing_more`; terminal_tests quit tests (`quit_guard_then_unsaved_files_still_ask` and the ctrl+q guard test); slash_tests `q_bang_cancelled_leaves_no_discard_behind`; remote_file_tests quit tests; window_frontend_tests close/SIGTERM tests; git_tests `removing_a_root_and_exit_shut_the_git_workers_down` (calls `event_loop::exit`); remote_git_tests `remote_git_parent_repo_above_the_server_folder_gives_no_watch_warning`, `remote_git_place_rebinds_when_its_link_is_replaced`, `git_scopes_to_active_place`; `place_audit_tests::*`; the i18n catalogue tests (6 new keys in both languages, same placeholders).

## Commands run
- `rustfmt --edition 2024 <7 changed .rs files>` then `--check` -> rc=0
- `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (CARGO_TARGET_DIR=qa-artifacts/gate1/target, one queued run; log qa-artifacts/P5C/check.log):
  ```
      Checking vr-ide v0.1.0 (/home/rainy/DEV/vr-ide/.claude/worktrees/p5c/crates/vr-ide)
      Finished `dev` profile [unoptimized + debuginfo] target(s) in 39.75s
  exit=0
  ```
  0 `warning`/`error` lines. No cargo test (USER-20).

## New states (this round)
- Exit wait for a cleanup run (bounded by `EXIT_WAIT`, 5 s): a child that ignores TERM gets KILL after TERM_GRACE (3 s) from the engine's runner. A worker stuck in an I/O call that never returns (a hung mount) is not waited for past the bound: the exit goes on and `quit.cleanup_unfinished` names the cleanup folder. No data risk: the trash list and the move-aside are atomic, and the next run finishes them. A second quit cannot happen: this runs in the exit sequence. Covered by the quit test (joined path); the timeout path is not tested (it would need a worker that ignores Stop for 5 s).
- Reload refusal: no new state.
- `parent_noticed`: a set that only grows, cleared when the place goes.

## Out-of-scope issues noticed
- A cleanup run that the user already stopped (s) still reads "removing files" in the quit question until its last item ends (phase stays Running until RunDone); harmless.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| one quit question | Q1 notes, commands/terminal.rs `running_message` | reused: the cleanup text is one more part of it (D199) |
| stop a run | commands/cleanup.rs `stop`, `View::stop` | reused in exit_with and shutdown_within |
| bounded exit wait + exit messages | commands/search.rs `shutdown_within`, `app.exit_messages`, `note` | same shape; reused exit_messages and note |
| run summary text | commands/cleanup.rs `apply_to` / `summary` | reused via apply_to on the drained messages |
| reload refusal | reload.rs `reload.replace_running` | same pattern, new key beside it |
| reconnect test rig | remote_git_tests `remote_git_place_rebinds_when_its_link_is_replaced`, `add_place`, `server_exec`, `Spy` | reused |
| held run rig | cleanup_tests `rig_with`, `docker_fake().hold`, `settle`, `answer`, `log_text` | reused (new helper `held_run`) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | nothing staged, committed, stashed or reset; `git status --short` in the worktree shows 9 modified, unstaged files |
| BASE-24 | pass | no merge in this task; the leader stages and commits |
| BASE-16 | pass | Q1's single question (`running_message`) and `cleanup::stop` reused; Reuse table above |
| COST-8 | pass | code edits through Edit/Write, i18n inserts with `perl -0pi -e`; no heredocs |
| USER-20 | pass | USER-20 "plugin 1.0.51 batch mode applies — each task may run ONE queued compile check" (amended rule): one queued `cargo check --workspace --all-targets` through run-heavy.sh, exit 0; no cargo test |

## Decisions and place rules (brief)
- D199 one quit question: pass. the cleanup text is part of `running_message`, so there is one Quit question; the test asserts one dialog and no second one after Quit anyway
- DC6 "a running removal is never left behind unseen": pass. Quit names the run; exit stops it and joins it (log results and "run ends", exit message); reload refused; tests above
- D221 one parent-repo notice: pass. parent-repo info once per place and repo across reconnects and folder changes (C-3 test)
- Watch only what is under an open root: pass. a server git watches only paths below its open folders (`watchable`), and watches through a removed folder are taken off (C-2 test); LOCAL unchanged
- place_audit markers exact: pass. no audited pattern added in non-test code; the git.rs marker rows (guarded 9, local-state 2, own-place 6) are unchanged

notes-table check: all rows ok except USER-20: the checker answers 'row does not repeat the rule text from user-rules.md' for every quote tried (four exact substrings of the USER-20 and amended USER-20 lines, also the form accepted in 04_dev_BUG-W1.md). The scripts may not be read, so the leader is asked to check this row.

## P5-U
Phase 5 U-3 and the P5-C re-check minor. Worktree `.claude/worktrees/p5c` (team/p5c, on ee59190). Progress: read app.rs quit, dialog.rs Enter, terminal.rs Cancel-first pattern, git.rs watch_repo/set_roots, vr-remote watch set refcounts and locate hook -> code -> tests -> rustfmt -> one cargo check.
- Files changed: crates/vr-ide/src/commands/app.rs, crates/vr-ide/src/git.rs, crates/vr-ide/src/terminal_tests.rs, crates/vr-ide/src/remote_git_tests.rs

### U-3 (major) merged quit question defaults to Save all
Change (commands/app.rs `quit`): the ConfirmDialog is built into a local; when the question names running work (`running` is Some: terminals, AI sessions or a cleanup run, from `unconfirmed_running_message`) `dialog.selected = 2` (Cancel), the same pattern as terminal.rs `quit_allowed_for` (`selected = 1`, its Cancel). Unsaved files without running work keep Save all first (unchanged). Label kept as `quit.save_all`: no existing i18n key says "save all and quit", so no new wording (as the finding allows).
Test (terminal_tests.rs) `quit_question_naming_a_running_terminal_starts_on_cancel`: sh terminal running + `a.txt` edited; ctrl+q -> one question naming the terminal and the unsaved file; Enter -> `app.quit` false, no dialog left, the doc still modified, the file on disk still `abc\n`, the terminal tab still there.
Fails on the old code (by reading): `ConfirmDialog::new` starts at `selected = 0`; Enter returns `Outcome::Chosen(0)` (ui/dialog.rs handle_key) -> `answer_quit(app, 0)` saves `a.txt` and sets `app.quit = true` -> the `!app.quit` assert fails (and the file would read `xabc\n`).

### P5-C re-check minor: `was` counted a folder just removed
Change (git.rs `watch_repo`): "reachable before" now means below a folder of `before` that is still open (`kept` = `before` ∩ `git.roots`). With `before` set, a held watch (flat or tree) that is not below a kept folder is taken off (`unwatch_dir` / `unwatch`, dropped from `flat_watches` / `tree_watches`) together with the unwatchable ones, and asked again below with the other paths not below a kept folder, so it is located through the folder that holds it now. The remote watch set is refcounted per path, so the take-off then add sends a fresh add for the path's new root (count 1 -> 0 -> 1); held once, never twice. `before = None` (add_repo) and LOCAL's git are unchanged (the re-check runs only for a server git). Doc comment of watch_repo updated. place_audit: no `.watch(` / `.watch_dir(` call added or moved; the two `// place: guarded` lines still sit right above their calls.
Test (remote_git_tests.rs) `remote_git_watch_held_through_a_replaced_folder_moves_to_its_parent`: the place is built on the test's own `RemoteFs` with `set_locate_hook` recording every path named on the helper. Place on a linked worktree `<other tmp>/wt`; the main repo folder `<tmp>/repo` added -> waits until the worktree repo holds `<tmp>/repo/.git/worktrees/wt`. Then `<tmp>` is opened, the locate record cleared, `replace_nested(<tmp>)` replaces `<tmp>/repo`, and `<tmp>/repo` is closed on the place's file system (released). It waits until the git dir is located again and still watched; asserts the released folder is gone from `fs.roots()`, the git dir is held exactly once, and no watch warning.
Fails on the old code (by reading): `was` matched `<tmp>/repo/.git/worktrees/wt` against `before` (which holds `<tmp>/repo`), so the path is neither taken off (still `watchable` under `<tmp>`) nor asked again -> nothing locates it after the replace -> "timed out waiting for the git dir asked again through the parent".
Out of scope (noted, not changed): no non-test vr-ide code calls `RemoteFs::close_root` when a server folder leaves a place, so in the app the replaced root stays open in the place's file system and `root_of` (longest match) still names it; the re-watch then goes through it again. Releasing a place's server root on the helper belongs to the places / workspace code. Also the take-off of an item whose root was already closed is sent with the path's new root id (vr-remote `release` re-locates), so the helper may keep a stale item of the closed root; vr-remote's concern.

### Tests for the gate
- terminal_tests.rs: `quit_question_naming_a_running_terminal_starts_on_cancel`
- remote_git_tests.rs: `remote_git_watch_held_through_a_replaced_folder_moves_to_its_parent`
- Related existing: terminal_tests `quit_guard_then_unsaved_files_still_ask` (ctrl+q, Esc: unchanged); slash_tests `q_bang_cancelled_leaves_no_discard_behind`; remote_file_tests quit tests (no running work: Save all still first); cleanup_tests `cleanup_view_quit_during_a_run_names_it_once_and_stops_it_with_its_log`; remote_git_tests `remote_git_worktree_git_dirs_follow_the_places_folders`, `remote_git_parent_repo_info_is_not_repeated_on_a_reconnect`, `remote_git_parent_repo_above_the_server_folder_gives_no_watch_warning`; `place_audit_tests::*`.

### Commands run
- `rustfmt --edition 2024` on the 4 changed .rs files -> rc=0
- `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (CARGO_TARGET_DIR=qa-artifacts/gate1/target, one queued run; log qa-artifacts/P5U/check.log):
  ```
      Checking vr-ide v0.1.0 (/home/rainy/DEV/vr-ide/.claude/worktrees/p5c/crates/vr-ide)
      Finished `dev` profile [unoptimized + debuginfo] target(s) in 30.33s
  exit=0
  ```
  0 `warning`/`error` lines. No cargo test (USER-20). Nothing left running.

### Rule compliance (P5-U)
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | nothing staged, committed, stashed, checked out or reset; `git status --short` shows the 4 files ` M` |
| BASE-24 | pass | no merge in this task; the leader stages and commits |
| COST-8 | pass | code, tests and these notes edited with Edit only; no heredocs |
| USER-20 | pass | one queued `cargo check --workspace --all-targets` through run-heavy.sh (log qa-artifacts/P5U/check.log); no cargo test |
| USER-13 | pass | commands/app.rs `quit`: `dialog.selected = 2` (Cancel) whenever the question names running work; test `quit_question_naming_a_running_terminal_starts_on_cancel` |

- D199 one quit question: pass. still one question (running + unsaved); only its preselected button changed; the test asserts one dialog
- Place watch rules (a watch never stays tied to a released folder): pass. watch_repo re-asks every held watch not below a still-open folder; test `remote_git_watch_held_through_a_replaced_folder_moves_to_its_parent`; LOCAL unchanged
