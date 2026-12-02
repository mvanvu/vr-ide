# FR-18 — RemoteFs::rename / move_to carry the server version to the new path

Worktree: .claude/worktrees/fr18 (branch fr18-task, base bf4a009). Side: be. Uncommitted.

## Progress
- (previous dev) red tests written, fix in fs.rs `Shared::move_docs`, fs_conformance 54 passed; a dist build was started — not needed (no client/binary change; the vr-remote tests and the guard prove the task).
- (resume) tests tightened: the helper now asserts the outcome (clean save → Ok; server changed after the rename → `DocError::ChangedOnDisk`, SEC-R14), added `move_to`, server-changed-after-rename and rename-onto-own-path cases.
- red proof on base fs.rs (bf4a009): 4 new tests failed with `expect: Absent` (the false "File Changed on Disk").
- with the previous fix: `rename_onto_its_own_path_keeps_the_version` failed (`retain` dropped the entry when from == to) → added the `from == to` guard.
- full vr-remote suite + clippy + guard: see below.

## Files changed
- crates/vr-remote/src/fs.rs — `Shared::move_docs(from, to)`: after a successful Rename the docs entries (token + highlight limit) of `from` and every path below it (whole components) move to `to`; entries under `to` are dropped first; from == to keeps all. Called by `rename` only on success (`move_to` goes through `rename`). A failed rename changes nothing.
- crates/vr-remote/tests/fs_conformance.rs — `fake_rename`, `assert_saves_expecting(.., server_changed)` and 6 tests.

## Root cause
`RemoteFs` keeps the last known server version (Token) per path in `Shared::docs`. `rename` did not move that entry, so a save to the new path had no token and sent `Expect::Absent`; the helper found the file present and the editor showed a false "File Changed on Disk" (safe, never overwrote).

## Red → green
Red (base fs.rs, new tests):
```
test fs_conformance::save_after_a_rename_still_asks_when_the_server_file_changed_since ... FAILED
test fs_conformance::save_after_a_rename_expects_the_version_known_for_the_old_path ... FAILED
test fs_conformance::save_after_move_to_expects_the_version_known_for_the_old_path ... FAILED
test fs_conformance::save_after_a_folder_move_expects_the_version_of_the_file_inside ... FAILED
panicked at fs_conformance.rs:766:9: Write { root: 0, rel: "b.txt", expect: Absent, ... }
```
Red (previous fix, before the from == to guard):
```
test fs_conformance::rename_onto_its_own_path_keeps_the_version ... FAILED  (expect: Absent)
```
Green: see Commands.

## Commands
`$TEAM_BIN/run-heavy.sh cargo test -p vr-remote` (exit 0):
```
unittests 70 passed · e2e_drop 9 · e2e_install 9 · e2e_sshd 1 · fetch 21 · fs_conformance 57 passed; 0 failed · git 17 · install 30 · pty 23 · reconnect 19 · search 18 · session 50 · testkit 6
```
Guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy:
- run 1: fmt diff in crates/vr-remote/src/fs.rs (the `moved` chain, line 362) → rustfmt on the two changed files only (layout only)
- run 2: `Finished \`dev\` profile ... in 1m 42s`, exit 0 (workspace clippy covers `clippy -p vr-remote --all-targets`)

Dist build: not needed and not run again (no binary/UI change). Nothing left running.

## Reuse
| Need | Found | Used |
|---|---|---|
| fake helper, open doc, take write | fs_conformance `fake`, `open_fake_doc`, `take_write`, `token_of`, `stamp` | reused |
| path below a folder | `Path::starts_with` / `strip_prefix` (whole components) | reused |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE (TDD red→green) | pass | 4 tests red on base, 1 red on the previous fix, all 57 green |
| BASE-10 related tests only | pass | vr-remote suite + guard only |
| BASE-14 no polling | pass | long runs in the background, no sleep/Monitor |
| BASE-15 stop only own | pass | no kill; every background task finished on its own |
| BASE-25 guard exactly | pass | guard command as written, exit 0 |
| BASE-38 formatters on own files | pass | rustfmt on fs.rs + fs_conformance.rs only |
| BASE-51 mutation copy + restore | pass | qa-artifacts/FR-18/fs.rs.fixed, cp back, cmp ok |
| COST (heavy via run-heavy, nothing left running) | pass | run-heavy for test + guard |
| COST-13 throwaway in qa-artifacts | pass | only fs.rs.fixed there |
| SEC-R14 conflict check kept | pass | save still sends Expect::Token(old version); `save_after_a_rename_still_asks_when_the_server_file_changed_since` asserts ChangedOnDisk; failed rename leaves the entry; entries under the target are dropped, never reused |

Counts: pass 10, n-a 0.
