# X7 Changes review: changed-file list, diff view, Keep / Revert with confirm and recovery copy
Worktree: /home/vu-dev/DEV/vr-ide/.worktrees/x7 (branch team/x7 from team/ux4 c64a7176). Not committed (leader commits by name; agents do not stage).
Status: DONE (session 3 finished the wiring, tests, red proof and notes).

## What was built
- vr-git `head.rs`: `Repo::head_blob` (ls-tree -z HEAD -- rel; raw blob, per-file cap → TooLarge), `Repo::has_filter` (check-attr -z filter), `unified(old, new, context)` (Myers via `similar`, 500 ms deadline, git hunk numbering, `\ No newline` marks). `read_commands.rs` allows `check-attr -z filter` and `ls-tree -z HEAD`.
- vr-core `write_bytes_if_seen(path, bytes, seen)`: exact bytes through the same temp-file + rename commit as a save, refused when the file's version is not the one seen; `write_atomic` takes byte chunks.
- vr-ide `recovery::write_bytes_copy`: private (0600, create_new, synced) copy under the recovery naming; Err when no complete copy exists.
- vr-ide `git.rs`: a per-place change counter (`change_count`) bumped by discoveries, file events under a repo and `.git` events.
- vr-ide `changes.rs` + `ui/changes_view.rs`: the CHANGES list in the side column (status letter, name, folder; loading / no repo / no changes / truncated / failed notes), the read-only diff tab (`± <file>`, header `<L>  <path>    k keep · r revert`, added / removed line backgrounds from `theme.diff_added_bg` / `diff_removed_bg`), Keep (hidden until git's status or the content changes), Revert (confirm with Cancel selected and the recovery note → thread: status re-check, head read, recovery copy, then the version-checked write; files not in the last commit go to the trash on this machine, deleted on a server only while unchanged; staged changes stay staged).
- Wiring: `Focus::Changes`, `App.changes`, tick / keys / diff keys / paste / mouse; `DialogAction::ChangesRevert`; explorer toggles take the side column back; `commands/changes.rs` (`changes.review`, `changes.open`, `changes.keep`, `changes.revert`); place table rows; i18n en / vi; `ctrl+shift+g` in keymap.toml (and in the --tui "cannot send" lists); docs/keymap.md, docs/usage.md.

## Decisions taken while the user is away
- D? (X7) Status for the list runs on the list's own thread (`Repo::status_in` on the repo clone GitState shares), not through GitState request plumbing: one counter in git.rs instead of a new request lane; X1 can move it onto the worker's status lane (D-UX4-12). Refresh: opening the list, after Keep / Revert, and 400 ms after a place's git change counter moves.
- D? (X7) Binary files on an SSH place: diff shows "binary file"; Revert of a binary is refused there; LOCAL binary reverts write the exact bytes. (D-UX4-8)
- D? (X7) Conflict and submodule rows: Revert refused with a notice; Keep works. (D-UX4-8)
- D? (X7) Staged changes stay staged (vr-git writes nothing to the index). (D-UX4-8)
- D? (X7) Files over the per-file cap (8 MiB): diff says too large, Revert refused. (D-UX4-8)
- D? (X7) Keep / Revert in the diff tab are the keys k / r (named in its header line) and palette commands; no mouse targets in the header (D-UX4-7, D-UX4-12).
- D? (X7) `explorer.toggle` / `explorer.toggle_focus` / `explorer.focus` while the list is shown put the explorer back in the side column (one side column, two views).
- D? (X7) Revert of a rename restores the old path from HEAD and moves the new path to the trash (copy kept first).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| atomic, version-checked write | vr-core document.rs `write_atomic`, `save_if_seen` | reused the commit path; added `write_bytes_if_seen` beside it |
| recovery copy naming | recovery.rs `write_entries` | reused its naming in `write_bytes_copy` |
| trash | `app.trash` (`vr_fs::Trash`, `FakeTrash` in tests) | reused |
| server write with version check | `PlaceFs::save_doc` + `PlaceSave::AsSeen` | reused |
| diff colours | theme.rs `diff_added_bg` / `diff_removed_bg` (unused until now) | reused |
| confirm dialog | `ui::dialog::ConfirmDialog` + `DialogAction` | reused |
| reload of open tabs after revert | `commands::file::reload_doc` (keeps unsaved edits in recovery first) | reused |
| repo fixtures | git_tests `Fixture` / `single` / `wait`, remote_git_tests `remote_single` | reused (`remote_single`, `Server` made pub(crate)) |

## Failure cases
- reverting the wrong file after the list changed → test changes_tests::revert_refuses_when_the_status_changed_since_the_list_was_drawn
- another writer between the check and the write → test changes_tests::revert_refused_by_safe_save_leaves_everything_as_it_was + vr-core document::tests::write_bytes_if_seen_refuses_a_version_written_after_it_was_seen
- crash halfway → n-a beyond vr-core's temp-file + rename commit, which write_bytes_if_seen reuses (test document::tests::write_bytes_if_seen_writes_exact_bytes_over_the_seen_version)
- no recovery copy → nothing written → test changes_tests::revert_without_a_recovery_copy_writes_nothing (modified and untracked rows)
- races between list refresh and revert → test changes_tests::revert_refuses_when_the_status_changed_since_the_list_was_drawn (status re-checked on the revert thread)
- SSH places → test changes_tests::ssh_revert_writes_through_the_helper (write through the helper, recovery copy, nothing in this machine's trash)
- binary file → test changes_tests::binary_file_shows_binary_and_reverts
- clean filter: vr-git blanks filter programs, so a filtered file with HEAD's bytes is never listed → test changes_tests::filtered_file_identical_to_head_is_not_listed; a filtered file that differs is refused → test changes_tests::filtered_file_that_differs_is_refused
- answers out of order (diff for an older row) → test changes_tests::only_the_latest_diff_is_shown
- double Revert → refused while one runs → test changes_tests::second_revert_while_one_runs_is_refused
- untracked / added goes to the trash, never unlinked → test changes_tests::untracked_revert_goes_to_the_trash
- Cancel → nothing written, no copy → test changes_tests::cancel_changes_nothing

## Tests added
- crates/vr-ide/src/changes_tests.rs: every_status_letter_is_listed, review_key_opens_the_list_and_again_goes_back, enter_opens_the_diff_with_line_kinds (diff text, kinds, `± a.txt` tab, row backgrounds), only_the_latest_diff_is_shown, keep_hides_until_the_content_changes, revert_of_a_modified_file_writes_head_and_keeps_a_recovery_copy (incl. staged stays staged), revert_of_a_deleted_file_brings_it_back, revert_of_a_rename_restores_the_old_name, untracked_revert_goes_to_the_trash, cancel_changes_nothing, revert_refuses_when_the_status_changed_since_the_list_was_drawn, revert_refused_by_safe_save_leaves_everything_as_it_was, revert_without_a_recovery_copy_writes_nothing, second_revert_while_one_runs_is_refused, binary_file_shows_binary_and_reverts, filtered_file_identical_to_head_is_not_listed, filtered_file_that_differs_is_refused, ssh_revert_writes_through_the_helper.
- crates/vr-ide/src/recovery.rs: bytes_copy_keeps_exact_bytes_under_a_new_private_name.
- crates/vr-core/src/document.rs: write_bytes_if_seen_writes_exact_bytes_over_the_seen_version, write_bytes_if_seen_refuses_a_version_written_after_it_was_seen, write_bytes_if_seen_of_an_absent_file_creates_only.
- crates/vr-git/src/head.rs: hunks_carry_the_context_asked_for, equal_texts_have_no_diff, a_new_file_and_a_removed_file_count_from_zero, a_missing_last_line_break_is_marked_and_crlf_is_not_shown; crates/vr-git/tests/read.rs: head_blob_reads_the_committed_entry_raw, has_filter_reads_the_attribute_only; exec.rs / security.rs `read_everything` call the new reads.
- Changed: crates/vr-ide/src/app_tests.rs key lists (legacy notice lists ctrl+shift+g, WINDOW_ONLY, KEYSET_V2 row `("global", "ctrl+shift+g", "changes.review")`, legacy byte 0x07).
- Snapshots changed: none.

## Red proof
Copy `qa-artifacts/X7/changes.rs.orig`; mutation in `RevertJob::restore`: the recovery copy removed and `write_bytes_if_seen` replaced by a plain `std::fs::write`. `cargo test -p vr-ide --lib -- changes_tests::revert`:
```
test changes_tests::revert_of_a_modified_file_writes_head_and_keeps_a_recovery_copy ... FAILED   (copies: left 0, right 1)
test changes_tests::revert_refused_by_safe_save_leaves_everything_as_it_was ... FAILED          (left "one\ntwo\nthree\n", right "another writer\n")
test changes_tests::revert_without_a_recovery_copy_writes_nothing ... FAILED                     (left "one\ntwo\nthree\n", right "mine\n")
test result: FAILED. 3 passed; 3 failed
```
Restored with `cp qa-artifacts/X7/changes.rs.orig crates/vr-ide/src/changes.rs` + `cmp`: identical ("restored").

## Commands run (final code)
- `run-heavy.sh cargo check --workspace --all-targets`: exit 0, 0 warnings (`Finished dev profile`).
- `run-heavy.sh cargo test -p vr-ide --lib -- changes_tests recovery legacy keyset key_ place_table i18n explorer remote_git git_tests dialog`: `test result: ok. 508 passed; 0 failed; 1392 filtered out`.
- `run-heavy.sh cargo test -p vr-git --no-fail-fast`: every binary ok (lib 44, read 16, 30, 11, 10, 8, 3, 1).
- `run-heavy.sh cargo test -p vr-core write`: `test result: ok. 40 passed`.
- `rustfmt --edition 2024 --check` on every changed .rs file: ok.
- Nothing left running.

## Self-review
- Revert order on the thread: git status re-check → HEAD blob → version (`seen`) → content → same bytes: Keep, nothing written → filter: refused → server + binary: refused → recovery copy (must succeed) → write only over the seen version. Removal: copy first, then trash (LOCAL, UI thread) or server delete only while the version is unchanged.
- The trash move of an untracked file happens on the UI thread after the copy; a write landing in between still goes to the trash (recoverable), never unlinked.
- Open tabs of a reverted file are reloaded with `reload_doc`, which keeps unsaved edits in recovery first; unmodified tabs of removed files close; modified ones stay.
- List answers carry an id and only the newest is applied; diff answers likewise; one revert per file at a time.
- `Outcome::Same` (file already equals HEAD) is reachable only when git lists a file whose bytes equal HEAD; with vr-git blanking filters that is a race, so it stays as a guard without its own test.
- Known limit: the list reads status on its own thread, not GitState's worker (D? above).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git -C .worktrees/x7 status`: only the files under ## Files; each traces to the X7 row (list, diff, keep/revert, vr-git head reads, write_bytes_if_seen, recovery, keymap, i18n, docs) |
| BASE-2 | pass | no server contract; vr-git read API added additively (head_blob, has_filter, unified); vr-core write_atomic callers unchanged in behaviour (document tests green: `cargo test -p vr-core write` 40 passed) |
| BASE-3 | pass | red proof above: 3 revert tests FAILED under the mutation, green on the final code; fix round 1: 15 new tests FAILED under one mutation per finding (## Fix round 1), all green on the final code ; quick pass 1: 4 new tests, each FAILED under its mutation (## Quick pass 1) ; quick pass 2: 6 new or changed tests written first, 4 FAILED on f71f4b4b for the finding they cover, 2 guards ok (## Quick pass 2) |
| BASE-4 | pass | ## Commands run (final code) holds the trimmed outputs |
| BASE-5 | pass | every cargo run through `$TEAM_BIN/run-heavy.sh`; nothing left running |
| BASE-6 | pass | comments in English, no history narration (`git diff` reviewed) |
| BASE-9 | pass | every path Revert writes, makes or removes is proved below the work tree with no link on the way (changes.rs `inside` / `kind_of`, tests symlinked_folder_*); recovery copies 0600 create_new and their folder synced (recovery.rs `write_bytes_copy`); all shown paths and errors pass `sanitize` (changes.rs); git reads go through vr-git's allow-list with filter programs blanked ; quick pass 1: the local write goes through a folder held open from the work tree with no link followed (changes.rs `Held` :1378, vr-core `write_bytes_if_seen_in` :1126), so a folder swapped for a link after the check cannot move it ; quick pass 2: a link met on the held walk is reported as outside (statat no-follow on ENOTDIR, changes.rs:1463), a plain file stays left to git; the write path is unchanged |
| BASE-10 | pass | related set only: vr-ide filters listed above, vr-git, vr-core write |
| BASE-11 | pass | work only in .worktrees/x7; main tree touched only for this notes file |
| BASE-14 | pass | long runs as background tasks, read once on completion |
| BASE-15 | pass | no pkill / killall; only own runs |
| BASE-16 | pass | ## Reuse table |
| BASE-19 | pass | notes kept per step across sessions 1-3 (this file) |
| BASE-21 | pass | no secrets in notes or code |
| BASE-22 | pass | names follow their place: `changes.*` commands, `[changes]` i18n, `changes.rs` / `changes_view.rs` / `changes_tests.rs` |
| BASE-23 | pass | every entry path to Revert (list key r, diff key r, palette `changes.revert`) goes through `ask_revert` → `answer_revert` → the same checked thread; tests revert_row (list key) and second_revert_while_one_runs_is_refused (palette path) |
| BASE-24 | pass | no git add / commit / stash by me |
| BASE-25 | pass | guard = `cargo check --workspace --all-targets`: exit 0; full suite and clippy at the batch gate per brief |
| BASE-32 | pass | D-UX4-7 (diff tab, k / r keys), D-UX4-8 (binary / SSH / staged / large rules), D-UX4-12 (own status thread; no mouse targets) followed; see ## Decisions |
| BASE-35 | pass | USER rows below |
| BASE-38 | pass | rustfmt only on the changed .rs files (list in ## Files), `--check` ok ; quick pass 1: rustfmt on the 6 changed files only ; quick pass 2: rustfmt on changes.rs and changes_tests.rs only |
| BASE-44 | pass | FakeTrash and the before_write hook walk the revert flow (untracked_revert_goes_to_the_trash, revert_refused_by_safe_save_leaves_everything_as_it_was) |
| BASE-46 | pass | final green runs after the last edit (round 1: vr-ide 90, vr-core 41, vr-fs place 13, vr-remote fs 13, vr-git all green; check exit 0, 0 warnings) ; quick pass 1: check exit 0, vr-core write 43, vr-fs place 14 + lib place 30, vr-ide changes+recovery 79, after the last edit ; quick pass 2: check Finished no warning, vr-ide changes+recovery 84 passed, after the last edit |
| BASE-51 | pass | mutations undone from `qa-artifacts/X7/changes.rs.orig` (round 0) and `qa-artifacts/X7/changes.rs.final` (round 1), `cmp` identical ; quick pass 1: `qa-artifacts/X7/{document,changes,place}.rs.qp1`, `cmp` identical ; quick pass 2: no mutation needed, the tests were red on the unchanged f71f4b4b code before the fix |
| BASE-54 | pass | build dir and logs only in `$TEAM_WS/qa-artifacts/X7/` |
| BASE-56 | pass | no feature beyond the row; Keep / Revert / list / diff only |
| COST-1 | pass | heavy runs through run-heavy.sh |
| COST-3 | pass | no polling loops; background notifications only |
| COST-5 | pass | nothing left running |
| COST-8 | pass | edits batched per file with perl / Edit |
| COST-9 | pass | no process left |
| COST-10 | pass | related set covers every changed module (changes, recovery, git, explorer, dialog, place_table, i18n, keyset, remote_git) |
| COST-16 | pass | outputs trimmed in notes |
| COST-26 | pass | related tests only, no full suite |
| COST-31 | pass | ## Failure cases written with tests; ## Self-review present |
| COST-37 | pass | one shared CARGO_TARGET_DIR `qa-artifacts/X7/target`, debug info off |
| REAL-6 | pass | short notices in plain words: "{path} reverted; your text is in {file}", "{path} changed on disk before the write; nothing was written" (i18n/en.toml [changes]) |
| REAL-8 | pass | rows show the file path relative to its folder and a status letter; no ids or keys |
| REAL-11 | pass | the list reuses the explorer's side column; the diff tab header is one line (design_taste: nvim-like density) |
| EASE-1 | pass | Revert defaults to Cancel; k / r are one key each in the list and the diff tab ; quick pass 2: after Keep or Revert from the diff tab the list gets the keys back on the next row (tests revert_from_the_diff_tab_*, keep_closes_the_diff_tab_*) |
| EASE-3 | pass | one primary action per view: Enter opens the diff; the diff header names k keep · r revert |
| EASE-4 | pass | Revert confirmed with Cancel selected, recovery copy always made first, refusals explain why (tests cancel_changes_nothing, revert_without_a_recovery_copy_writes_nothing) |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | pass | one key `ctrl+shift+g` → `changes.review` (keymap.toml:62, docs/keymap.md row); app_tests desktop / WINDOW_ONLY / KEYSET_V2 checks green; k / r are in-view keys of the list and diff tab, not keymap bindings |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | refresh timing, stale-answer drop, refusal choice and recovery naming are all decided in code (changes.rs) |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | changed files name no project, host, account or company (`git diff` reviewed; tests use temp repos) |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | n-a | nothing removed in this task; the old AI review names were not brought back (`grep -rn "ai_changes\|ai::review" crates docs`: 0 hits) |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | pass | docs/usage.md Git section: six one-line plain items; docs/keymap.md one row |

n-a: BASE-7 (no commit in this task) · BASE-8, BASE-17, BASE-28 (no dependency or toolchain change; `similar` already in the workspace) · BASE-12, BASE-13 (no other repository or shared environment) · BASE-18 (no sub-agents) · BASE-20, BASE-47 (nothing removed or renamed) · BASE-26 (no rewrite) · BASE-27, BASE-30 (tests use temp dirs, no shared data) · BASE-29, BASE-40, BASE-41 (no browser, outward write or credentials) · BASE-31 (no containers) · BASE-33, BASE-36 (desktop TUI app on this machine only) · BASE-34 (no step was denied) · BASE-37 (no runtime defect reported) · BASE-39, BASE-53 (no schema or stored-value change) · BASE-42 (one test runner, cargo) · BASE-43 (no access fix) · BASE-45 (criteria from the row and decisions) · BASE-48, BASE-49 (no external state read back) · BASE-50 (developer, not verifier) · BASE-52 (one request) · BASE-55 (no e2e suite in the project)
n-a: COST-2 (developer role only) · COST-4, COST-18, COST-19, COST-20, COST-21 (no full or e2e run; batch gate runs it) · COST-6 (no audit) · COST-7 (no data or page to check) · COST-11 (no e2e) · COST-12, COST-14 (no requests, CI or deploy) · COST-13 (no scripts) · COST-15, COST-17 (no snapshots or images) · COST-22 (worktree build output is in qa-artifacts, not the worktree) · COST-23, COST-25 (no long verification run or load) · COST-24 (build dir already warm from sessions 1-2) · COST-27, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader / qc / reviewer duties) · COST-28 (no flake seen) · COST-38 (profile build mode per brief: check + related tests) · COST-39 (no process spawned outside cargo)
n-a: REAL-1 (no UI spec; layout given in the row) · REAL-2 (no seed or demo data) · REAL-3 (terminal app; density follows the explorer) · REAL-4 (existing theme tokens only) · REAL-5 (no icons) · REAL-7 (no motion) · REAL-9 (no optional content) · REAL-10 (terminal, no browser scrollbars) · REAL-12 (no design source; USER-3) · REAL-13 (the list keeps the explorer's right separator)
n-a: EASE-2 (no UI spec main-task table; USER-3) · EASE-5 (qc walks the build)

## Files
crates/vr-git/src/head.rs (new)
crates/vr-git/src/lib.rs
crates/vr-git/src/read_commands.rs
crates/vr-git/tests/exec.rs
crates/vr-git/tests/read.rs
crates/vr-git/tests/security.rs
crates/vr-core/src/document.rs
crates/vr-core/src/lib.rs
crates/vr-ide/src/recovery.rs
crates/vr-ide/src/git.rs
crates/vr-ide/src/changes.rs (new)
crates/vr-ide/src/changes_tests.rs (new)
crates/vr-ide/src/ui/changes_view.rs (new)
crates/vr-ide/src/ui/mod.rs
crates/vr-ide/src/lib.rs
crates/vr-ide/src/commands/mod.rs
crates/vr-ide/src/commands/registry.rs
crates/vr-ide/src/commands/changes.rs (new)
crates/vr-ide/src/app.rs
crates/vr-ide/src/app_tests.rs
crates/vr-ide/src/places.rs
crates/vr-ide/src/remote_git_tests.rs
crates/vr-ide/src/commands/dialog.rs
crates/vr-ide/src/commands/explorer.rs
crates/vr-ide/src/ui/tabs.rs
crates/vr-ide/src/ui/editor_view.rs
crates/vr-ide/src/place_table.rs
crates/vr-ide/src/i18n/en.toml
crates/vr-ide/src/i18n/vi.toml
crates/vr-config/defaults/keymap.toml
docs/keymap.md
docs/usage.md
crates/vr-fs/src/place.rs
crates/vr-fs/tests/place.rs
crates/vr-remote/src/fs.rs

## Fix round 1
Findings of review_X7.md, each `fixed`:
1. blocker symlinked folder: fixed. Every path is checked before anything is read or written: plain names only, each folder from the work tree down a real folder or absent, the file itself no link (`inside` / `kind_of`; on SSH by listing the parent through the place's `children`, paths beside the opened folder refused). Refusal `Outside`, notice `refused_outside`.
2. blocker SSH delete race: fixed. The server file is renamed aside (`.vr-ide-revert-<pid>-<ns>`, helper rename never replaces), its bytes compared with the copy, then deleted; a mismatch renames it back (`refused_changed`), a failed put-back names the aside file (`refused_aside`).
3. major deleted folder: fixed. Absent folders are made (one `create_dir` each, re-proved a real folder); a refused write removes the local ones again while empty.
4. major filter on deleted files: fixed. `has_filter` runs for every restored path, present or not.
5. major mode: fixed. HEAD's exec bit is applied on the temp file before the swap (vr-core `write_bytes_if_seen(.., exec)`, `with_exec`); a mode-only row is rewritten with the same bytes and no copy; `Same` no longer turns into a Keep. SSH: the helper keeps an existing file's mode and makes new ones without exec, so a mode-only row and a deleted executable are refused (`refused_mode`).
6. major rename partial: fixed. Every check and every recovery copy of both paths runs before the first write; a failure after a write reports `partial` ("a.txt partly reverted: b.txt was left as it is (...)") and reloads the written tabs.
7. major SSH metadata: fixed. New `WorkspaceFs::read_bytes(path, max)` (LocalFs, RemoteFs, PlaceFs, test Spy): bytes plus version, no document state touched, no link followed out; the diff and Revert use it. The version used for the server write is the one the bytes came with.
Minors: SSH reads capped at the 8 MiB `max_file` (helper `max`, `FileTooLarge` → `TooLarge`): fixed. A Keep whose version read fails is dropped with a `keep_failed` notice: fixed. Recovery folder fsynced after the copy (EINVAL tolerated): fixed, n-a test (a power loss cannot be simulated; code read). Local trash checks the version on the UI thread first, else `refused_changed`: fixed.

D? (X7) the removal of an untracked or added filtered file stays allowed: the recovery copy is the file's own bytes, so nothing is lost.
D? (X7) on SSH, folders made for a refused write stay (empty); the helper has no remove-if-empty call.

### Tests added (changes_tests.rs unless named)
mode_only_change_is_reverted_not_hidden, deleted_executable_comes_back_executable, deleted_filtered_file_is_refused, symlinked_folder_is_never_written_through, symlinked_folder_of_a_rename_is_never_written_through, file_of_a_deleted_folder_comes_back, rename_whose_new_path_is_refused_writes_nothing, rename_whose_removal_fails_says_what_was_done, untracked_file_written_after_the_copy_stays_out_of_the_trash, keep_whose_version_cannot_be_read_is_not_kept, ssh_removal_keeps_a_write_made_before_the_delete, ssh_removal_of_a_file_that_changed_puts_it_back, ssh_diff_and_revert_reads_leave_the_open_tab_state_alone, ssh_revert_over_the_size_cap_is_refused, ssh_mode_changes_are_refused_with_a_notice, ssh_symlinked_folder_is_refused; vr-core document::tests::write_bytes_if_seen_gives_and_takes_the_exec_bit; vr-fs tests/place.rs refuses_all also calls `read_bytes`.

### Failure cases (round 1)
- path traversal (`..`, absolute) → `inside` refuses non-Normal components; n-a test: git never lists such a path, so no fixture can make the row
- symlinked folder (deleted row, rename old path, SSH) → tests symlinked_folder_is_never_written_through, symlinked_folder_of_a_rename_is_never_written_through, ssh_symlinked_folder_is_refused
- race: write between check and server delete → ssh_removal_keeps_a_write_made_before_the_delete; before the move → ssh_removal_of_a_file_that_changed_puts_it_back; local trash → untracked_file_written_after_the_copy_stays_out_of_the_trash
- partial writes (rename) → rename_whose_new_path_is_refused_writes_nothing, rename_whose_removal_fails_says_what_was_done
- folder swapped for a link between the check and the write by a local user: n-a, out of reach without per-component `openat`; the window is the time of one write

### New states (round 1)
- the aside file on SSH: quit / Esc / call that never returns → the revert thread is detached; the aside file stays under its hidden name and the original path is free (no data lost, the bytes are in the copy and in the aside file); an error halfway → put back, or the notice names it; a concurrent writer → writes a new file at the path, never deleted (test above); a second request → refused while one runs (existing test second_revert_while_one_runs_is_refused).
- folders made by Revert: an error halfway → removed while empty (local); input changing → the write is version-checked as before.

### Red proof
One mutation per finding in a copy of the final changes.rs (link allowed in `inside`; plain delete of the path on SSH; `make_dirs` skipped; filter check off; exec ignored and mode-only treated as same; old path restored before the new one is planned; partial reported as "nothing was written"; SSH read through `open_doc(at, 0)` without the cap; failed keep kept; trash version check off). New tests under it: 15 FAILED, 2 ok — ssh_symlinked_folder_is_refused (the helper itself refuses that write; kept as a guard) and the first form of the SSH tab test, which was rewritten to reload through the place and then FAILED at `assert!(doc.highlight)`. Restored with `cp qa-artifacts/X7/changes.rs.final`, `cmp` identical.

### Commands run (final code)
- `run-heavy.sh cargo check --workspace --all-targets` → exit 0, 0 warnings
- `cargo test -p vr-ide --lib -- changes_tests recovery remote_git` → 90 passed
- `cargo test -p vr-core --lib -- write` → 41 passed
- `cargo test -p vr-fs --test place` → 13 passed
- `cargo test -p vr-remote --lib -- fs` → 13 passed
- `cargo test -p vr-git` → all targets ok (44, 10, 3, 16, 30, 1, 8, 11 passed)
- `rustfmt --check` on the changed .rs files → ok

### Self-review (round 1)
- Every write, folder creation and removal goes through a step planned after `inside`; no path reaches `write_bytes_if_seen`, `save_doc`, `create_dir`, `rename`, `delete` or the trash without it.
- The SSH removal never deletes the path itself, only the aside name after its bytes equal the copy.
- `Outcome::Same` only reports; nothing is kept.
- capabilities.md: `WorkspaceFs::read_bytes` added to the vr-fs line.

### Files (round 1)
crates/vr-core/src/document.rs
crates/vr-fs/src/place.rs
crates/vr-fs/tests/place.rs
crates/vr-ide/src/changes.rs
crates/vr-ide/src/changes_tests.rs
crates/vr-ide/src/i18n/en.toml
crates/vr-ide/src/i18n/vi.toml
crates/vr-ide/src/recovery.rs
crates/vr-remote/src/fs.rs

DONE X7

## Quick pass 1
Findings of review_X7.md (re-check), each `fixed`:
1. [minor] N1 check-then-write race (changes.rs plan_restore → write): fixed. On this machine the write no longer goes by path. `Held::open` (crates/vr-ide/src/changes.rs:1385) opens the work tree, then each folder below it one plain name at a time with `openat(O_DIRECTORY | O_NOFOLLOW)`; an absent folder is made with `mkdirat` in the folder held before it. A link anywhere on the way is refused at this moment (`Outside`), a file in place of a folder gives `LeftToGit`. The write then runs through the held folder: new `vr_core::write_bytes_if_seen_in(dir, dir_path, name, ..)` (crates/vr-core/src/document.rs:1126) reaches the folder by its `/proc/self/fd/<fd>` entry (`held_dir` :1171), so the temp file, the swap and any conflict copy land in that folder even if a name on its path is replaced afterwards. The final name is never resolved through a link: a link there is refused, and the commit itself (NOREPLACE / EXCHANGE) only renames entries of the held folder. Folders made on the way are removed again from the folder each was made in (`unlinkat(REMOVEDIR)`, `Held::remove_made` :1449) when the write is refused. `make_dirs` (:1360) is now the SSH path only.
   - SSH: unchanged; the helper already resolves every path beneath the opened folder with no link followed out (vr-server fs_write.rs `place` / `resolve`).
   - Limit: on a system with no `/proc/self/fd` (not Linux, or /proc not mounted) `held_dir` falls back to the folder's path after checking it still names the held folder (dev + inode), so a swap in the one write's time stays possible there.
   - Limit: the trash move of an untracked file (UI thread, `trash_if_seen`) still goes by path; its version check compares dev + inode, so a file reached through a swapped folder is refused, except within the time of the trash call. The trash API takes paths only; out of this finding's scope.
2. [minor] N2 `LocalFs::read_bytes` doc vs code: fixed in both. The code now opens with `O_NOFOLLOW` (crates/vr-fs/src/place.rs:252); a link at the path fails with `InvalidInput` ("a link is not followed"). The trait doc (:107-111) now says what each place does: a server place refuses a link out of the opened folder; a local place refuses a link at the path itself and, knowing no workspace bound, leaves the folders on the way to the caller. Why both: no caller reads local files through it today (`read_current` has its own `symlink_metadata` path), but a future caller trusting the doc then gets no bytes of a link's target; a containment check of the folders needs a root the local place does not have, so the doc names that limit instead of claiming it.

### Tests added (quick pass 1)
- crates/vr-core/src/document.rs `write_bytes_if_seen_in_stays_in_the_held_folder_when_its_path_becomes_a_link` (:1587): the folder is opened, renamed away and replaced by a link to another folder; a modified and a new file are written into the held folder, nothing appears in the link's target, no temp file left.
- crates/vr-core/src/document.rs `write_bytes_if_seen_in_never_writes_through_a_link_at_the_name` (:1614): a dangling link put at an absent name after its version was taken → `ChangedOnDisk`, the link's target is not created; `../x` is refused as not a plain name.
- crates/vr-ide/src/changes_tests.rs `folder_swapped_for_a_link_after_the_check_is_never_written_through` (:607): after every check passed (`before_write` hook), `sub` becomes a link out of the work tree; Revert of the deleted `sub/a.txt` writes nothing there (not even a temp file) and warns once.
- crates/vr-fs/tests/place.rs `place_fs::local_read_bytes_reads_a_file_and_refuses_a_link_at_the_path` (:640): a plain file reads with the same version as `seen`; a link at the path to a file outside → `InvalidInput`.

### Failure cases (quick pass 1)
- folder swapped for a link between the check and the write → tests held_folder (vr-core) and folder_swapped_for_a_link (vr-ide)
- dangling link placed at the file name → test never_writes_through_a_link_at_the_name
- partial write left behind → the held-folder test asserts no temp file stays; refused writes take back the folders made (`Held::remove_made`); n-a test for that cleanup: no hook point lies between `Held::open` and the write, and the round-1 path is unchanged in effect
- symlink follow on read → test local_read_bytes_reads_a_file_and_refuses_a_link_at_the_path

### Red proof (BASE-51 copy-mutate-restore)
Copies: `qa-artifacts/X7/document.rs.qp1`, `changes.rs.qp1`, `place.rs.qp1`.
- M1 `held_dir` returns the folder path (path write): `write_bytes_if_seen_in_stays_in_the_held_folder…` FAILED (document.rs:1602: the path write follows the link, finds no such file there and is refused, and the new file would land in the link target); the link-at-name test stays ok (not its target).
- M2 final name resolved through links (`resolve_links`, as `write_bytes_if_seen` does): `write_bytes_if_seen_in_never_writes_through_a_link_at_the_name` FAILED (document.rs:1627, the target outside was created).
- M3 changes.rs back to round-1 behaviour (no `O_NOFOLLOW` on the walk, path write `write_bytes_if_seen`): `folder_swapped_for_a_link_after_the_check_is_never_written_through` FAILED (changes_tests.rs:621, a file appeared outside); symlinked_folder_* and file_of_a_deleted_folder_comes_back stayed ok.
- M4 `O_NOFOLLOW` removed from `LocalFs::read_bytes`: `local_read_bytes_reads_a_file_and_refuses_a_link_at_the_path` FAILED (place.rs:652, the link was read).
- Note: removing only the explicit link check in `write_bytes_if_seen_in` keeps the link-at-name test green: the no-replace commit refuses on its own; the check is a second guard.
Restored with `cp` from the copies; `cmp` identical for all three files.

### Commands run (final code)
- `run-heavy.sh cargo check --workspace --all-targets` → `Finished dev profile`, exit 0, no warning
- `cargo test -p vr-core --lib -- write` → 43 passed
- `cargo test -p vr-fs --test place` → 14 passed; `cargo test -p vr-fs --lib place` → 30 passed
- `cargo test -p vr-ide --lib -- changes recovery` → 79 passed
- rustfmt on the changed files only

### Self-review (quick pass 1)
- No local Revert write reaches a path string any more: `Held::open` → `write_bytes_if_seen_in` with the held fd; the fd lives until the write returns.
- Behaviour unchanged elsewhere: SSH writes, the trash path, `write_bytes_if_seen` (still exported for other callers) and document saves are untouched; refusal kinds keep their notices.
- capabilities.md: `write_bytes_if_seen_in` added to the vr-core document line; the `read_bytes` entry says what each place does with links.

### Files (quick pass 1)
crates/vr-core/src/document.rs
crates/vr-core/src/lib.rs
crates/vr-fs/src/place.rs
crates/vr-fs/tests/place.rs
crates/vr-ide/src/changes.rs
crates/vr-ide/src/changes_tests.rs

DONE X7-QP1

## Quick pass 2
Findings (review_X7.md `## Re-check 2`, 05_qc_X7.md `## QC on f71f4b4b`), each `fixed`:
1. [minor N3] wrong refusal reason for a link swapped in mid-path: fixed. `Held::open` (crates/vr-ide/src/changes.rs:1463): on `ENOTDIR` from the no-follow folder open, `statat(&held.dir, name, AtFlags::SYMLINK_NOFOLLOW)` decides — a link → `Refusal::Outside` ("is under a linked folder or outside the repository; nothing was written"), a plain file → `Refusal::LeftToGit`, a stat error → `Refusal::Failed`. Nothing else in the write path changed.
2. [LOW] focus left the list after a Revert: fixed. Root cause: the QC walk reverts from the diff tab (a click on a row opens the diff, which takes the keys); the revert closes that tab and the keys stayed with the editor. New `close_diff_of` (changes.rs:854) closes the diff tab of the change and, when that tab had the keys and the list is shown, gives them to the list (`Focus::Changes`). The list's rebuild already puts the cursor on the row that took the file's place (the next one, or the one before at the end). A revert started from the list keeps the focus as before.
3. [LOW] diff tab of a Kept file stayed open: fixed. `keep_change` calls `close_diff_of` (changes.rs:848) after the rebuild; `finish_revert` uses the same helper (changes.rs:1559) in place of its inline block (same behaviour). Keeping another file leaves the diff tab alone.

### Tests (quick pass 2), crates/vr-ide/src/changes_tests.rs
- `folder_swapped_for_a_link_after_the_check_is_never_written_through` (:607): now also asserts the warning text is the outside / linked one.
- `folder_swapped_for_a_file_after_the_check_is_left_to_git` (:635): a plain file replaces `sub` after the checks; the file stays, the warning says "cannot be reverted here" (guard).
- `revert_from_the_diff_tab_gives_the_keys_back_to_the_list` (:921): Enter on b.txt, `r`, Left, Enter → diff tab closed, focus on the list, cursor on c.txt; Up → a.txt; `r` opens the dialog.
- `revert_of_the_last_row_from_the_diff_tab_selects_the_row_before` (:941).
- `keep_closes_the_diff_tab_of_the_kept_file` (:951): `k` in the diff tab and `k` in the list with that file's diff behind it both close the tab; the list keeps the keys.
- `keep_of_another_file_leaves_the_diff_tab_open` (:973) (guard).

### Red proof
Tests written before the fix, run on the unchanged f71f4b4b code: `folder_swapped_for_a_link…` FAILED (:628, warning text was refused_git), `keep_closes_the_diff_tab…` FAILED (:955, diff tab still open), `revert_from_the_diff_tab…` FAILED (:928, focus Editor), `revert_of_the_last_row…` FAILED (:942, focus Editor); `folder_swapped_for_a_file…` and `keep_of_another_file…` ok (guards of behaviour that must not change). All green after the fix. No mutation or file copy was needed.

### New states (quick pass 2)
None added: `close_diff_of` only closes a tab and moves focus. A Keep whose version cannot be read brings the row back (unchanged), with its diff tab already closed; the file is untouched and Enter reopens the diff.

### Commands run (final code)
- `run-heavy.sh cargo check --workspace --all-targets` → `Finished dev profile`, no warning
- `run-heavy.sh cargo test -p vr-ide --lib -- changes recovery` → `test result: ok. 84 passed; 0 failed`
- rustfmt on changes.rs and changes_tests.rs only

### Self-review (quick pass 2)
- Refusal classification only; no write, folder creation or removal path changed (`git diff` of changes.rs: the ENOTDIR arm, the import line, the helper and its two calls).
- Focus moves only when the closed diff tab had the keys; a user on another tab or in the list is not moved.

### Files (quick pass 2)
crates/vr-ide/src/changes.rs
crates/vr-ide/src/changes_tests.rs

DONE X7-QP2

## Port onto ux4
`git merge --no-commit team/ux4` (484e2ccf) in .worktrees/x7 on ccc4c423. Auto-merged: app.rs, commands/dialog.rs, commands/explorer.rs, commands/mod.rs, lib.rs, place_table.rs, remote_git_tests.rs, ui/editor_view.rs, ui/mod.rs, i18n en/vi, docs/usage.md. Four files conflicted; resolved by hand, not staged (the leader concludes the merge):
- crates/vr-config/defaults/keymap.toml (header comment): X8 removed `ctrl+i` (read mode), X7 added `ctrl+shift+g`, the agent task added `ctrl+shift+a` → "ctrl+shift+s, ctrl+shift+g or ctrl+shift+a: run those commands from the command palette (f1) instead."
- docs/keymap.md (top paragraph): same list — `ctrl+shift+f`, `ctrl+shift+r`, `ctrl+shift+s`, `ctrl+shift+g` and `ctrl+shift+a`.
- crates/vr-ide/src/git.rs `fs_event`: X7's `git.changes += 1` (change counter for the changes list) kept, with ux4's `entry_mut` (it changes the entry's status) in place of `entry`.
- crates/vr-ide/src/app_tests.rs: `WINDOW_ONLY` = f, r, s, g, a (ctrl+i gone with read mode). `legacy_terminal_notice_lists_only_unreachable_user_keys`: the notice now lists five keys (f, r, s, g, a). The ux4 side asserted three; with the merged keymap the app lists `ctrl+shift+a` (bound by terminal.agent, no reachable key) as well, so the test asserts all five and 4 separators. Test change only, no code change.
- Semantic seams checked: `changes::handle_key` / `handle_diff_key` still wired in the merged app.rs (:1539, :1566); the diff tab stays `read_only` with read mode removed; X1's explorer git status and X7's list both compile on the shared vr-git status API.
- No snapshot changed by the merge resolution (the `snapshot` filter is green with no `.snap.new`; the snapshot files in `git status` come from team/ux4 itself).

### Results (merged tree, CARGO_TARGET_DIR qa-artifacts/X7/target; logs qa-artifacts/X7/port/)
- `run-heavy.sh cargo check --workspace --all-targets` → Finished, no warning
- `cargo test -p vr-ide changes` → 56 passed · `recovery` → 29 passed · `explorer_git` → 9 passed · `snapshot` → 65 passed
- `cargo test -p vr-git` → 125 passed · `cargo test -p vr-core write` → 43 passed
- `cargo test -p vr-ide --lib -- app_tests` → 35 passed (after the notice test fix; it failed once with 5 keys listed vs 3 expected)
- rustfmt on app_tests.rs and git.rs only (`--check` clean for git.rs)

### Files (port, resolved by hand)
crates/vr-config/defaults/keymap.toml
crates/vr-ide/src/app_tests.rs
crates/vr-ide/src/git.rs
docs/keymap.md

DONE X7-port
