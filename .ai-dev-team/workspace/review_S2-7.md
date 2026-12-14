# Review S2-7 — saved-connection store (commit b9e8370a, base 9c47ae74)

Scope: `git diff 9c47ae74 b9e8370a` (store.rs, store_tests.rs, ssh/mod.rs). Code + security review, read-only, no suites run.

## Findings

[minor] crates/vr-ide/src/ssh_conn/store.rs:450-454 — a concurrent save can make another window's load refuse the whole list
Scenario: window B saves (rename of the temp over the file) between window A's `symlink_metadata` and `open` in `load()` (which takes no lock). A opens B's new, valid, own 0600 file; the dev/ino compare differs, so `load()` returns `Refused::Unreadable` and A shows the store-refused row in place of every connection until its next load. The window is microseconds wide, and how much it matters depends on when S2-13/S2-19 call `load()` (uncertain). The compare adds no safety here: O_NOFOLLOW already refuses a link, and `refused(&opened)` re-checks the type, owner, mode and size of what was opened.
Fix: on a dev/ino mismatch, run the read again (at most 3 tries) before returning `Unreadable`; or drop the compare and rely on `refused(&opened)`. Test: hold the lstat result, swap in a valid file, then read; expect the new list.

[minor] crates/vr-ide/src/ssh_conn/store.rs:502-510 — an existing state folder is not made 0700 or checked (brief: "dir 0700"; BASE-16 reuse)
Scenario: `<state>` already exists as 0775 (created under umask 002 by another state file) or as a symlink. `create_private_dir` is a no-op, so the store lives in a group-writable folder. A same-group local user can unlink and replace `ssh-connections` or the lock file. The owner checks stop them from injecting entries, but they can make the list refused (owner mismatch) or split the lock across two inodes. This is low impact: it needs a malicious member of a shared group, and session.rs `private_dir` usually tightens the same folder first.
Fix: make `session::private_dir` `pub(crate)` (it creates 0700, refuses a link or a foreign owner, and removes group/other bits) and call it in `Store::folder`, which also removes the duplicated pattern. Test: pre-create `state/` with 0775, save, and assert 0700.

[minor] crates/vr-ide/src/ssh_conn/store.rs:843-852 — the name filter misses invisible default-ignorable characters
Scenario: a name such as `web\u{E0041}` (tag character), `a\u{FE0F}`, `\u{3164}x` (Hangul filler) or `a\u{034F}b` passes `name_ok`, so two rows can look the same while their names differ. SEC-S2-3 asks for "no zero-width". The impact is cosmetic: the name never reaches an argv word.
Fix: also refuse U+034F, U+115F-1160, U+17B4-17B5, U+180B-180F, U+3164, U+FE00-FE0F, U+FFA0, U+1D173-1D17A and U+E0000-E0FFF (the Unicode Default_Ignorable_Code_Point set). Add one row to the BAD table.

Brief failure cases checked against the diff:
- Partial write: not visible (the temp file is synced, then renamed; the folder is synced).
- Symlinked store: not followed (lstat, then O_NOFOLLOW, then an fstat re-check). The lock file is opened with O_NOFOLLOW and owner-checked; the temp file is opened with O_EXCL after an unlink.
- Hand-edited file: validated at load (`to_list` → `validate(Mode::Load)`), and the injection table is run at both save and load.
- Unique-name search: bounded at MAX_ENTRIES+1 candidates.
- Tests: use tempdirs only. The process-wide umask change follows an existing pattern (remote_connect_tests) and no umask-dependent test is affected.

The ssh/mod.rs refactor keeps the same behaviour: an empty user or host still returns None.

## Files read
- crates/vr-ide/src/ssh_conn/store.rs (whole, b9e8370a)
- crates/vr-ide/src/ssh_conn/store_tests.rs (helpers, refusal/lock/concurrency/injection/argv tests)
- crates/vr-ide/src/ssh/mod.rs (diff)
- crates/vr-ide/src/recovery.rs:380-394 (create_private_dir/file, callee)
- crates/vr-ide/src/ui/safe_text.rs:40-57 (is_unsafe_char, callee)
- crates/vr-ide/src/session.rs:1340-1352, 1438-1470 (same pattern, reuse check)
- crates/vr-ide/src/newest_tests.rs:192-232 (umask interplay)
- $TEAM_WS/04_dev_S2-7.md, 02_tasks-ssh2.md row S2-7, 02_plan-ssh2.md Data model/Contracts, 01_spec-ssh2.md AC-2, 02_threat-model-ssh2.md SEC-S2-1..4, 10, decisions.md D-SSH2-6/12, user-rules.md USER-13/21

## Rule check S2-7
| Rule | Result | Evidence |
|---|---|---|
| AC-2 | pass | All fields are saved and survive a reload (`a_saved_connection_survives_a_restart_with_every_field`); port defaults to 22; the file is 0600 (`the_file_is_private_whatever_the_umask`); it holds no secret (`the_file_holds_only_the_listed_keys`); the root-row display is S2-13's |
| SEC-S2-1 | pass | Write: temp via `create_private_file` (O_EXCL, 0600, same folder) + `sync_all` + rename + folder sync, all under `flock`, with a 2 s Busy limit (store.rs:478-536). Load refuses links, non-regular files, other owners, `mode & 0o022`, files over 256 KiB and lists over 128 entries; a refused file is never rewritten by any change (`assert_never_rewritten`). Folder tightening: see minor 2 |
| SEC-S2-2 | pass | `FileEntry` has no secret field; only `has_password`/`has_passphrase` flags; key-set test |
| SEC-S2-3 | pass | Checked at save and load with the shared `user_ok`/`host_name_ok`/`v6_ok` rules, port 1-65535, absolute paths ≤ 4096 without controls, name rules; injection table at both save and load; argv words come only from `target()` → `Target::parse` (argv snapshot test). Minor 3 (default-ignorable characters in names) |
| SEC-S2-4 | pass | `new_id` uses `ConnId::random` (getrandom, 32 hex) and avoids ids already listed or in `pending_delete`; tests `ids_are_unique_and_hex` and `remove_then_add_gives_a_new_id` |
| SEC-S2-10 | pass | `pending_delete` is kept, survives a reload and is joined in the same write as `remove(id, true)`; `pending_done` removes it; file format unchanged per D-SSH2-12 |
| USER-13 | pass | Code picks the defaults (port, unique name, `~/` expansion, id); no model decision |
| USER-21 | pass | Added lines use only neutral placeholders (host.example, 192.0.2.10, id_example, project-a, /home/user); local.md has no `## Private terms` section to grep |

APPROVED

## Re-check quick pass 1

Scope: `git diff b9e8370a 3b402a30` (store.rs, store_tests.rs, session.rs visibility of `private_dir`). Read-only, no suites run; red/green logs per the notes "Quick pass 1" (4 red, 44 green).

Findings: none. Each of the three earlier minors is fixed:

1. Load during a concurrent save (store.rs:430-475). The dev/ino compare is gone. The opened descriptor is still fully re-checked by `refused(&opened)` (type, owner, mode `& 0o022`, size), opened with O_NOFOLLOW|O_NONBLOCK (so a link fails as `Refused::Link`, and a FIFO cannot hang the read before the not-a-regular-file check), and the read is capped by `take(MAX_BYTES + 1)`. Only a writer to the folder can swap the file, and that folder is now 0700 and owned by the user (fix 2), so SEC-S2-1 is not weakened. The `read_with(&dyn Fn())` seam is acceptable outside `cfg(test)`. It is a private fn (reached only from the child `tests` module), its one production caller passes a no-op closure, it takes no input from outside, and it costs one indirect call. A `#[cfg(test)]` thread-local hook like `FAIL_BEFORE_RENAME` would match the file's existing pattern better, but this is style, not a finding. Test `a_save_between_the_check_and_the_open_does_not_make_a_valid_file_unreadable` swaps in a copy (0600, own, valid) at the exact point where the race happens.
2. Folder (store.rs:507-515). `Store::folder` → `session::private_dir`, which creates the folder 0700, refuses a link or a foreign owner, and removes group and other bits. It runs on every `with_lock` and `write`. The session.rs change is the visibility keyword only (body untouched), so session-file behaviour is unchanged; the chmod is idempotent if a session and a store call it at the same time. Tests: `an_open_state_folder_is_made_private` (0755 → 0700) and `a_linked_state_folder_is_refused` (no file is written through the link). The duplicated pattern is removed (BASE-16).
3. Name characters (store.rs:847-869). Checked against the Unicode Default_Ignorable_Code_Point set (DerivedCoreProperties): 00AD, 034F, 061C, 115F-1160, 17B4-17B5, 180B-180F, 200B-200F, 202A-202E, 2060-206F, 3164, FE00-FE0F, FEFF, FFA0, FFF0-FFF8, 1BCA0-1BCA3, 1D173-1D17A, E0000-E0FFF. Every range is covered: 200E-200F and 202A-202E come through `safe_text::is_unsafe_char` → `hidden`, and the rest are explicit. The removed explicit `180E` is covered by `180B..=180F`. The test table has no row for 1BCA0-1BCA3 or FFF8, but the code covers both; this is not a finding.

## Files read
- `git diff b9e8370a 3b402a30` (all three files)
- crates/vr-ide/src/ssh_conn/store.rs:380-520, 572-597 (3b402a30)
- crates/vr-ide/src/session.rs:1436-1470 (`private_dir` body)
- crates/vr-ide/src/ui/safe_text.rs:30-57 (`hidden`, `is_unsafe_char`)
- $TEAM_WS/04_dev_S2-7.md "Quick pass 1"

## Rule check S2-7
| Rule | Result | Evidence |
|---|---|---|
| AC-2 | pass | Unchanged by the pass; the earlier save/reload tests stay green (44 passed) |
| SEC-S2-1 | pass | Folder is now created or made 0700, and a link or foreign owner is refused (store.rs:507-515, two new tests); load keeps O_NOFOLLOW + the fstat `refused(&opened)` + the size cap; the dropped dev/ino compare added no check that the fstat does not already make |
| SEC-S2-2 | pass | No change to `FileEntry` or the key set |
| SEC-S2-3 | pass | `hidden_char` covers the full Default_Ignorable_Code_Point set (with `is_unsafe_char`); checked at both save and load through `name_ok`; test `default_ignorable_characters_are_refused_in_a_name` |
| SEC-S2-4 | pass | Id generation is untouched |
| SEC-S2-10 | pass | `pending_delete` handling is untouched |
| USER-13 | pass | No model decision added |
| USER-21 | pass | The new tests use only `host.example`, `next` and `real` |

APPROVED
