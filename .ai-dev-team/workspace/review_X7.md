# Review X7 — Changes review (list, diff, Keep / Revert)

Scope: `git diff team/x7~1 team/x7` (2b1cf5bd, 32 files). Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.
I could not build a scratch repo to prove the symlink case: the guard blocks `git add`, even in a scratch repo. The findings below come from reading the code and from git's documented behavior.

## Findings

[blocker] crates/vr-ide/src/changes.rs:968 (restore), :1024 (remove) — CWE-59: Revert writes outside the work tree through a symlinked folder
Scenario: HEAD has the tracked file `sub/a`. In the work tree, `sub` is a symlink to `../outside` (or to `~/.ssh` in a downloaded repo). git treats a path below a symlink as removed (`check_removed` → `has_symlink_leading_path`), so the list shows `D sub/a`. The user presses r and confirms. `restore` builds `workdir.join("sub/a")`. `fs.seen` and `read_now` both follow the folder link, because `symlink_metadata` only skips a link in the last part of the path. `write_bytes_if_seen` then puts `create_temp` in `outside/` and renames over `outside/a`, or creates the file there if it does not exist. The same happens for a rename's `from` path. `remove` never checks its path either: a `../x` entry in a crafted index (uncertain whether git lists it) would be moved to the trash. `head_blob`'s `relative()` blocks `..` only on the restore path.
Fix: in `steps()`, before reading anything, require every part of `rel` (and `from`) to be `Component::Normal`. Require every existing folder from `workdir` down to the file's parent to be a real folder, not a link (`symlink_metadata`). Or check that `canonicalize(parent)` starts with the canonical `workdir`. Otherwise refuse with `LeftToGit`. Add tests: a folder replaced by a link to outside, for both a deleted row and a rename row. Nothing outside may be written or read.

[blocker] crates/vr-ide/src/changes.rs:1040-1043 — SSH removal can delete another writer's newer bytes
Scenario: an untracked file on the server, written by a build or a log writer. `remove` copies version V1, checks `fs.seen == V1`, then sends a plain `fs.delete` in a second round trip. A write of V2 between the check and the delete is deleted for good: no copy, no trash. The severity anchor makes any such race a blocker, and no stress test covers it.
Fix: make the delete conditional. One option is a helper op that deletes only while the version matches. Another is `fs.rename(at, <sibling .vr-ide-revert-N name>)`, then check the moved file's version, then delete it (or rename it back and refuse when it differs). Add a test with the `before_write` hook writing between the check and the delete.

[major] crates/vr-ide/src/changes.rs:996-998 — Reverting a file whose folder was deleted always fails
Scenario: `rm -rf src/old` (or `git mv dir newdir`, then revert of the rename). Revert of `D src/old/a.rs` reaches `write_atomic` → `create_temp(src/old)` → ENOENT, and shows "revert failed (No such file or directory)". Restoring files of a deleted or renamed folder never works.
Fix: after the containment check, create the missing parent folders inside the work tree (`create_dir_all`; on SSH `fs.create_dir`). Add a test.

[major] crates/vr-ide/src/changes.rs:978 — The filter check is skipped for deleted files, so Revert writes the LFS pointer or git-crypt ciphertext
Scenario: the user deletes `img.png`, which is stored with `filter=lfs`, and reverts it. `current` is `None`, so `has_filter` is never asked. The raw blob (the pointer text) is written, the notice says "reverted", and the row disappears. git compares the raw bytes, so it also calls the file clean. The image is silently replaced by a 130-byte pointer. D-UX4-8 / brief: filters off.
Fix: call `has_filter(rel)` whatever `current` is, and refuse with `Filter`. Test: delete a filtered file, revert it, expect a refusal and no file written.

[major] crates/vr-ide/src/changes.rs:965, :975-976, :1098-1100 — The file mode is never restored, and a mode-only change is hidden as "kept"
Scenario A: delete the tracked executable `run.sh` and revert it. `write_atomic` creates the file 0666&umask, so the exec bit is lost and git now lists `M run.sh`. Scenario B: `chmod +x a.txt`, then r. The bytes equal HEAD, so the outcome is `Same`. `keep_change` hides the row with "already matches the last commit" while git still reports it changed. The developer's self-review says `Same` is reachable only in a race; it is reachable in both cases above.
Fix: apply HEAD's mode (0755 / 0644 & umask) when the file is created, and restore the mode when only the mode differs. Never turn `Same` into Keep when the mode differs. Add tests for both scenarios.

[major] crates/vr-ide/src/changes.rs:930-935 — Rename revert writes the old path, then reports "nothing was written" when removing the new path fails
Scenario: `git mv a b`, then edit `b` past 8 MiB, or make the recovery folder unwritable. `restore(from)` writes `a`: it was absent, so no copy was needed. `remove(b)` then fails with `TooLarge`, `Recovery`, `LeftToGit`, `BinaryOnServer` or SSH `ChangedMeanwhile`. `Err` throws away `done`, the notice says "…nothing was written", and open tabs of `a` are not reloaded. Both files now exist and the user is told otherwise.
Fix: run every check and copy for both paths before any write. Or return a partial outcome that lists what was written, and reload those tabs.

[major] crates/vr-ide/src/changes.rs:673 — On SSH, `read_now` uses `open_doc(at, 0, false)`, which rewrites the path's shared remote metadata
Scenario: vr-remote's `open_doc` calls `set_token(path, token, Some(0))` (vr-remote/src/fs.rs:1147). After an SSH revert, `finish_revert` → `reload_doc` reads `max_highlight = 0` from that metadata, so the open tab loses syntax highlighting. Opening the diff of an open, unmodified remote file does the same. Also: when a revert is refused after the read (`Filter`, `BinaryOnServer`, `Recovery`, `ChangedMeanwhile`), the token is moved to a version the open tab never saw. A later Save of that tab can then overwrite another writer's change without the changed-on-disk question. This last part is uncertain: it depends on remote change detection I did not trace.
Fix: read the current bytes on SSH through a read that does not touch the per-path document metadata (add a `PlaceFs` raw read), or save the old metadata and put it back. At the least, pass the tab's real `max_highlight`.

[minor] crates/vr-ide/src/changes.rs:673-677 — SSH reads are capped by the protocol's 16 MiB, not by the 8 MiB cap
Scenario: a 12 MiB file on a server reverts, while the same file on this machine is refused (D-UX4-8: ">8 MiB cannot be reverted").
Fix: check `bytes.len() > max` in `read_now`'s remote branch and return `TooLarge`.

[minor] crates/vr-ide/src/changes.rs:543 — A Keep whose version read failed hides the row until git changes the status
Scenario: `fs.seen` errors, so `seen` stays `None`, and `(None, _) => true` keeps the path hidden through later content edits.
Fix: forget the keep (show the row again) when the version answer is an error.

[minor] crates/vr-ide/src/recovery.rs:405 — The recovery copy is fsynced, but its folder entry is not
Scenario: a power loss right after the revert's rename, which does fsync its own folder, can leave the copy's name missing from the recovery folder.
Fix: fsync the recovery folder after `create_private_file` succeeds.

[minor] crates/vr-ide/src/changes.rs:1124-1126 — The local trash move runs later without a version check
A write between the copy and the trash ends up in the trash, so nothing is lost. The notice then names a copy that is older than the trashed file. Note only.

## Test judged: `filtered_file_identical_to_head_is_not_listed`
Valid, and its name matches what it asserts (vr-git compares raw bytes because filters are blanked). It now tests the list, not Revert, so the `Outcome::Same` branch has no test, and that branch is reachable (finding 5). Keep it, and add the mode-only and filtered-deleted revert tests named above.

## Files read
All 32 changed files were read in the diff. changes.rs was read in full. changes_tests.rs: the helpers, the filter tests and the SSH test, the rest by name and assertion. Followed callees: vr-git read_commands.rs (allow-list), cmd.rs FIXED_CONFIG / DRIVER_KEYS, repo.rs `relative`, status.rs `path_of`; vr-core document.rs `write_atomic`, `create_temp`, `resolve_links`, `still_fresh`, `from_bytes` / `to_bytes`; vr-fs place.rs (trait ops); vr-remote fs.rs `open_doc`, `save_doc`, `read`, `set_token`, `reload_doc`.

## Rule check X7
| Rule | Result | Evidence |
|---|---|---|
| LIFE — confirm before a destructive action | pass | `ask_revert`: ConfirmDialog with Cancel selected (changes.rs:845-855); separate wording for trash and server delete |
| LIFE — recovery copy before any write | pass | `copy()` comes before `write_bytes_if_seen`, `trash` and `delete`; an `Err` stops (changes.rs:989-991, 1031); test revert_without_a_recovery_copy_writes_nothing |
| LIFE — write only over the version read | pass (local) | `seen` is read before the content; `write_bytes_if_seen` checks again at the swap (document.rs:1083); SSH `save_doc AsSeen` |
| LIFE — no silent loss / partial | fail | findings 4 (filter pointer written), 5 (mode, Same hides), 6 (rename partial reported as nothing) |
| LIFE — races | fail | finding 2 (SSH delete window); status re-check passes (changes.rs:912-918); a second revert is refused (changes.rs:858-867) |
| LIFE — trash vs delete | pass | LOCAL goes to `app.trash`; server delete only after the version check (race: finding 2) |
| LIFE — rename revert | fail | old path restored, new path trashed, but partial failure is misreported (finding 6), and it fails when the folder is gone (finding 3) |
| BASE-9 / SEC — paths outside the work tree | fail | finding 1 (local symlinked folder); SSH reads are confined by the helper (`allow_outside=false`, vr-remote fs.rs:855) |
| BASE — filters disabled | fail | finding 4; `filter.*.clean/smudge/process` blanked on every git call (cmd.rs DRIVER_KEYS) |
| BASE — binary over SSH refused | pass | changes.rs:986 (`is_binary(head)`), :679 (current) |
| BASE — 8 MiB cap | fail (minor) | local and head pass; SSH current not capped (finding 8) |
| BASE — staged untouched | pass | vr-git has no index-writing command; only `ls-tree`, `cat-file blob`, `check-attr`, `status` are used |
| vr-git `filter` / `ls-tree -z HEAD` on the allow-list | pass | `check-attr ... filter` reads the attribute only; `ls-tree` without `--name-only` and `cat-file blob <oid>` run no filter or textconv (`--textconv` / `--filters` not allowed, ALWAYS_REFUSED); security.rs `read_everything` covers head_blob / has_filter |
| BASE-3 tests for changed behaviour | fail | no tests for a symlinked folder, a deleted folder, a filtered deleted file, a mode-only change or a rename partial failure |
| COST-31 failure cases | fail | the notes have no row for path traversal or symlinked folders, which the brief lists, and that defect is present (finding 1) |
| USER-5 | pass | `ctrl+shift+g` → `changes.review` only (keymap.toml:62); k / r / Enter / Esc are in-view keys, with no second binding |
| USER-21 | pass | no project, host or account names in the diff (grep of the added lines) |
| USER-25 | pass | docs/usage.md: six plain one-line items; keymap.md: one row; no decision IDs |

CHANGES_REQUESTED X7

## Re-check (fix round 1, commit 8e7dbfab, 9 files)
Read: the round diff `team/x7~1..team/x7` in full (changes.rs, changes_tests.rs, document.rs, vr-fs place.rs and tests/place.rs, vr-remote fs.rs, recovery.rs, i18n en/vi). Followed: vr-server fs_write.rs `rename` (`rename_noreplace`). This verdict replaces the round-0 line above.

| # | Finding | Result | Evidence |
|---|---|---|---|
| 1 | blocker: write through a symlinked folder | fixed | `inside` (changes.rs:1277-1308) runs before any read or write, in `plan_restore` :1098 and `plan_remove` :1149. Only plain path names; each folder is checked with `symlink_metadata` (`kind_of` :1313); a link gives `Outside`, a link as the file gives `LeftToGit`. On SSH the parent is listed, and paths beside the opened folder are refused. Tests symlinked_folder_is_never_written_through, …of_a_rename…, ssh_symlinked_folder_is_refused |
| 2 | blocker: SSH delete race | fixed | `delete_on_server` :1219-1251: rename to an aside name, compare the bytes with the copy, then delete the aside name only. The helper's rename never replaces (vr-server fs_write.rs:750 → `rename_noreplace`), so a put-back never overwrites a file written at the path meanwhile; when it fails, `MovedAside` names the aside file. An aside-name collision fails with `Exists`, and nothing is replaced. Tests ssh_removal_keeps_a_write_made_before_the_delete, …puts_it_back |
| 3 | major: deleted folder | fixed | `make_dirs` :1349, one `create_dir` at a time, each checked to be a real folder; a refused write removes the folders it made (local) :1197. Test file_of_a_deleted_folder_comes_back |
| 4 | major: filter on a deleted file | fixed | `has_filter` runs for every restored path :1110. Test deleted_filtered_file_is_refused |
| 5 | major: mode / Same hides | fixed | `write_atomic(.., exec)` + `with_exec` (document.rs); a mode-only change is rewritten with no copy :1125-1131; `Same` only shows a notice :1424. SSH refuses mode changes (`ModeOnServer`). Tests mode_only_change_is_reverted_not_hidden, deleted_executable_comes_back_executable, ssh_mode_changes_are_refused_with_a_notice |
| 6 | major: rename partial | fixed | `steps` :1033-1087 plans every path, then makes every copy, then writes; a failure after a write reports `partial` and reloads the written tabs :1476-1492. Tests rename_whose_new_path_is_refused_writes_nothing, rename_whose_removal_fails_says_what_was_done |
| 7 | major: SSH metadata side effects | fixed | `read_current` :714 uses `WorkspaceFs::read_bytes`; vr-remote `read_bytes` calls `read_max` with no `set_token`. Test ssh_diff_and_revert_reads_leave_the_open_tab_state_alone |
| 8 | minor: SSH 8 MiB | fixed | `read_bytes(at, max)` → `max.min(MAX_FILE)`, `FileTooLarge` → `TooLarge`. Test ssh_revert_over_the_size_cap_is_refused |
| 9 | minor: failed Keep read | fixed | poll_keeps :864-868 drops the keep and warns. Test keep_whose_version_cannot_be_read_is_not_kept |
| 10 | minor: recovery folder fsync | fixed | recovery.rs `sync_dir` after `sync_all`; EINVAL is accepted |
| 11 | minor: trash without version check | fixed | `trash_if_seen` :1505. Test untracked_file_written_after_the_copy_stays_out_of_the_trash |

New holes checked:
- TOCTOU between `inside()` and the write: a folder could be swapped for a link, or a dangling link placed at the file, after the check and before `write_bytes_if_seen`. Only a local process that can already write in the work tree can do that, and the window lasts one write. A hostile repo checked out on disk is static and cannot reach it. Filed as minor N1.
- Aside name: `.vr-ide-revert-<pid>-<ns>`; the server rename never replaces, so a collision is refused rather than overwriting anything. OK.
- Rename-back failure: `put_back` turns into `MovedAside(path)`; the bytes stay in the aside file and in the recovery copy, and the notice names the aside file. OK.
- A writer that keeps the file open (`>>` append) and writes between the compare and the delete loses those bytes. This is how deleting a file that another process holds open always behaves, the user confirmed the delete, and the window is milliseconds. Note, not a finding.
- D? (X7) decisions: removing an untracked filtered file keeps its own bytes in the copy, and empty folders left on SSH are harmless. Both accepted.

[minor] N1 crates/vr-ide/src/changes.rs:1098 → :1178 — The work-tree check and the write are separate steps
Scenario: a local process swaps `sub` for a link after `inside()` and before `write_bytes_if_seen`. The temp file and the rename land under the link target.
Fix (later): walk the folders with `openat(O_NOFOLLOW | O_DIRECTORY)` and write through the final folder's fd, or check `inside()` again right before the swap.

[minor] N2 crates/vr-fs/src/place.rs (`LocalFs::read_bytes`) — Wrong safety claim on the trait
The trait doc says "a link out of the workspace is not followed", but the local implementation uses `File::open`, which follows links. X7 does not call it on this machine (`read_current` has its own `symlink_metadata` path), but a future caller would trust the doc.
Fix: open with `O_NOFOLLOW` (plus a containment check), or narrow the doc to the remote implementation.

## Rule check X7 (re-check)
| Rule | Result | Evidence |
|---|---|---|
| LIFE — no silent loss / partial | pass | items 4-6 above |
| LIFE — races | pass | item 2 (aside + compare + noreplace put-back), item 11 (trash version check); residual N1 minor |
| LIFE — rename revert | pass | items 3 and 6 |
| BASE-9 / SEC — outside the work tree | pass | item 1; N1 minor |
| BASE — filters disabled | pass | item 4 |
| BASE — 8 MiB cap | pass | item 8 |
| BASE-3 tests | pass | 16 new tests plus vr-core exec test; red proof in notes (15 FAILED under mutation, 2 guards explained) |
| COST-31 failure cases | pass | round-1 failure cases list traversal, symlinked folder, races, partial; TOCTOU stated as a known limit |
| USER-5 / USER-21 / USER-25 | pass | no change to keys or docs this round; i18n en/vi have the same 8 keys |

APPROVED X7

## Re-check 2 (round 2: N1/N2 fix)
Read: `git show f71f4b4b` in full (changes.rs, changes_tests.rs, vr-core document.rs + lib.rs, vr-fs place.rs + tests/place.rs). Followed: `write_atomic` / `still_fresh` / `safe_replace` callers in document.rs (paths the held write passes through), `read_current` changes.rs:690-728 and the other `read_bytes` caller :1248, `inside` :1287, refusal texts (en.toml :629, :636). Probe in scratch (removed afterwards): `open(link_to_dir, O_RDONLY|O_DIRECTORY|O_NOFOLLOW)` returns ENOTDIR, `O_NOFOLLOW` alone returns ELOOP.

| # | Finding | Result | Evidence |
|---|---|---|---|
| N1 | TOCTOU inside()→write | closed | changes.rs:1178 `Held::open` walks from the work tree with `openat(.., NOFOLLOW|DIRECTORY|CLOEXEC)` one plain name at a time (:1400-1444), `mkdirat` in the held parent. document.rs:1126 writes via `held_dir` :1171 → `/proc/self/fd/N`. That is a kernel magic link that jumps straight to the held dentry and does not re-resolve a path string, so the temp file, the NOREPLACE/EXCHANGE renames, the conflict copy and the dir fsync all stay in the held folder. A link put at the final name after the :1147 check cannot send a write out: `write_atomic` follows it only for `metadata` and a write-open with no truncate. The renames move the link entry itself. `create_if_absent` refuses over it. Tests: held_folder (vr-core) and link_at_the_name, plus vr-ide folder_swapped_for_a_link. |
| N2 | read_bytes doc vs code | closed | place.rs:252 `O_NOFOLLOW`, ELOOP → `InvalidInput` (:255); doc :107-111 now states each place's limit. Callers: changes.rs:714 is reached only for server places (the local branch returns at :712); :1248 is server only. No local caller reads through a link, so nothing breaks. Test local_read_bytes_… |

Failure cases from the brief:
- fd leaks: none. Every open carries CLOEXEC, `try_clone` uses F_DUPFD_CLOEXEC, and `Held` drops at the end of the write block or is consumed by `remove_made`. Depth bounds the `made` fds.
- `/proc/self/fd` following a swapped link: no. The magic link resolves to the open file's path object. `same()` checks dev+inode before use.
- mkdirat leftovers: every error after a `mkdirat` calls `remove_made` (:1416, :1424, :1441), and so does a failed write (:1186). `unlinkat(REMOVEDIR)` runs in the parent fd, so it never removes a non-empty folder or a link.
- Fallback when `/proc/self/fd` is missing: it does what the notes and the doc (:1168-1170) claim, a dev+inode check followed by a write by path. This is never weaker than round 1. The residual window stays on macOS (cfg linux/android only) and when /proc is not mounted. This matches the stated limit, so it is a note.
- Symlinked work-tree root: `openat(CWD, workdir)` follows links in the root itself (trusted, from git), and `abs.strip_prefix(workdir)` matches because `abs` is built from it. OK.
- Trash move of untracked files stays by path (notes' stated limit). The dev+inode version check confines it to the trash call's own window, and it is recoverable. Note.

New finding:

[minor] N3 crates/vr-ide/src/changes.rs:1437-1438: a link swapped in on the way gets the wrong refusal text
Scenario: after `inside`, `sub` is replaced by a link. With `O_DIRECTORY|O_NOFOLLOW`, Linux returns ENOTDIR for a trailing link, not ELOOP (probed). So the user reads "sub/a.txt cannot be reverted here (conflict or submodule)" instead of `refused_outside`. Nothing is written. The `Errno::LOOP` arm is in practice unreachable for this case. The dev notes claim `Outside`, and the vr-ide test only counts warnings (changes_tests.rs:625), so it does not catch this.
Fix: on ENOTDIR, `statat(&held.dir, name, AtFlags::SYMLINK_NOFOLLOW)` and map a link → `Outside`, a file → `LeftToGit`. Assert the notice text in folder_swapped_for_a_link_….

Notes (not findings): a folder with `x` but no `r` permission now fails the `O_RDONLY` open (`O_PATH` would avoid it on Linux). `/proc/thread-self/fd` would also cover a process whose main thread has exited, which cannot happen in a Rust main.

## Rule check X7 (re-check 2)
| Rule | Verdict | Evidence |
|---|---|---|
| BASE-9 / SEC (CWE-59, CWE-367) never write outside the work tree, check at the moment of the write | pass | N1 row: no-follow walk + held-fd write via the `/proc/self/fd` magic link; link at name not followed by any write; fallback limit documented (document.rs:1168-1170) |
| LIFE races | pass | swap after the check cannot move the write; the version check plus NOREPLACE/EXCHANGE commit are unchanged; trash by path is a stated, recoverable limit |
| LIFE partial writes | pass | temp file in held folder removed by `TempGuard`; held-folder test asserts no temp left |
| LIFE cleanup on refusal | pass | `remove_made` on every refusal path after mkdirat and on a failed write (:1186, :1416, :1424, :1441), done with `unlinkat` in the parent fd |
| COST-26 each new test fails on the old code | pass | vr-ide folder_swapped_for_a_link: on 8e7dbfab the hook swap is followed by `write_bytes_if_seen` → `resolve_links`, which creates outside/a.txt (dev M3 FAILED). place.rs test: old `File::open` reads the link (M4 FAILED). The vr-core tests cover a new function: mutations M1 (path write) and M2 (resolve links) each FAILED |
| USER-21 | pass | diff names no project, host, account or company; tests use temp dirs |
| USER-22 | pass | `remove_made_dirs` removed with 0 hits left (`grep -rn remove_made_dirs crates docs`) |

APPROVED X7

## Re-check 3 (quick pass 2)
Read: `git show ccc4c423` in full (changes.rs +46/-13, changes_tests.rs +134). Followed: `diff_active` changes.rs:574 and `close_doc` (it does not touch focus).

| # | Item | Result | Evidence |
|---|---|---|---|
| N3 | ENOTDIR → refused_git for a link swapped in | closed | changes.rs:1463: on ENOTDIR, `statat(&held.dir, name, SYMLINK_NOFOLLOW)` (relative to the held fd, no follow) gives link → `Outside`, other → `LeftToGit`, stat error → `Failed`; `remove_made` still runs after it. Test folder_swapped_for_a_link_… now asserts the outside text (red on f71f4b4b at :628); guard folder_swapped_for_a_file_… |
| qc LOW 1 | focus leaves the list after Revert from the diff tab | closed | `close_diff_of` changes.rs:854 reads `had_keys = diff_active` before closing and gives `Focus::Changes` only when the diff tab had the keys and the list is shown. Tests revert_from_the_diff_tab_… and …last_row… (red on f71f4b4b: focus Editor) |
| qc LOW 2 | Kept file's diff tab stays open | closed | `keep_change` :848 calls `close_diff_of` after `rebuild`. It acts only when the shown diff is that change (key match). Tests keep_closes_the_diff_tab_… (red at :955), guard keep_of_another_file_… |

Write path: unchanged beyond the refusal classification. The changes.rs diff is the import line, the ENOTDIR arm, the new helper and its two calls (`keep_change`, `finish_revert` :1559, where it replaces the inline block with the same behaviour). `openat`/`mkdirat`/`write_bytes_if_seen_in`/`remove_made` are untouched, and vr-core and vr-fs are not in the diff.

New findings: none. A swap between the failed `openat` and the `statat` only changes which refusal text is shown, and nothing is written either way.

## Rule check X7 (re-check 3)
| Rule | Verdict | Evidence |
|---|---|---|
| BASE-9 / SEC (CWE-59, CWE-367) | pass | write path unchanged since re-check 2; `statat` is no-follow and relative to the held fd |
| LIFE races | pass | as re-check 2; the classification race changes only the text |
| LIFE partial writes | pass | unchanged |
| LIFE cleanup on refusal | pass | `held.remove_made()` still follows the new ENOTDIR arm (changes.rs ~:1472) |
| COST-26 each new test fails on the old code | pass | 4 tests FAILED on f71f4b4b for their finding (notes ## Quick pass 2 Red proof). Each assertion matches the old behaviour it targets: refused_git text, focus Editor, diff tab still open. The 2 guards hold behaviour that must not change |
| USER-21 | pass | no project, host, account or company named; temp-repo fixtures |
| USER-22 | pass | nothing removed by name; the inline block was replaced by the helper, so no leftover |

APPROVED X7
