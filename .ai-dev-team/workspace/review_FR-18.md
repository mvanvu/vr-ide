# Review FR-18 — RemoteFs::rename / move_to carry the server version (opus)

Scope: `git -C .claude/worktrees/fr18 show 29460d7`. Rules: BASE, COST, SEC-R14. Decision D93.

## Files read
- crates/vr-remote/src/fs.rs — read (the diff, plus `commit`, `save_own`, `save_doc`, `changed_docs`, `root_of`, `rename`, `move_to`)
- crates/vr-remote/tests/fs_conformance.rs — read
- Contracts followed: crates/vr-server/src/fs_write.rs `rename` (`rename_noreplace`, same path is a no-op); crates/vr-ide/src/commands/explorer.rs `rename_then`, `retarget`, `check_tab_free`; crates/vr-ide/src/place_jobs.rs `run_paths`

## Checks
- Whole-component prefix: `Path::starts_with` / `strip_prefix` match whole components (`/w/d` never matches `/w/dd`). The folder-move test covers the sibling. Same rule as `retarget` in the app, so docs entries and tab paths move together.
- from == to: guarded. Matches the helper, where the same path is a no-op. Covered by a test.
- Failed rename: `?` returns before `move_docs`. Covered by a test. A lost answer after the server has renamed leaves both the entry and the tab at the old path, which is consistent with each other.
- Entries already at the target: the helper never replaces anything (`rename_noreplace`), so any entry at or below `to` is stale. The app also refuses a rename or move onto a path a tab holds (`check_tab_free`). Dropping those entries cannot hand a token to a tab that still points at the target.
- SEC-R14: the carried token is (dev, ino, size, mtime, sha256). A rename keeps the inode and the mtime, so a save expects exactly the version that was loaded. A server change after the rename still gives `Conflict` and then `ChangedOnDisk` (test `save_after_a_rename_still_asks_when_the_server_file_changed_since`). Only a token that matches the same inode with the same bytes is accepted, so the check is not weakened. A cross-filesystem rename fails with EXDEV and nothing moves.
- Saves in flight on the old path: `run_paths` keys the rename job on `[from, to]` and starts it only after earlier jobs on those paths. A save to the old path therefore commits before `move_docs` runs. In vr-remote, `move_docs` holds only the `docs` mutex and takes no other lock while holding it, so there is no lock-order problem. A direct API race, which the app never produces, ends in a false "changed on disk" prompt, never in an overwrite.
- Trailing slash: `to.join("")` stores the key `/w/b.txt/`. Path equality and hashing compare whole components, and `root_of` strips the root prefix to give the relative path `b.txt` (checked in a scratch program). Nothing breaks. Windows-style paths do not apply: the helper side is Unix and the paths are absolute PathBufs.
- Targeted run: `cargo test -p vr-remote --test fs_conformance -- rename move` gave 10 passed, 0 failed.

## Findings

[minor] crates/vr-remote/src/fs.rs:356-364 — the doc comment and one behaviour do not match their reason or have no test
Scenario: the comment says the entries under `to` are "gone with the replaced files", but the helper never replaces a file (`rename_noreplace`). The `retain` only clears stale entries, for example a file deleted outside the editor. No test fails if the `retain` is removed (for example: a stale entry under a target folder, then a folder move onto that name). Users see no change in behaviour, because `check_tab_free` stops any tab from using such an entry.
Fix: reword the comment ("entries at or below `to` are stale: the helper never replaces, so whatever held that path is already gone") and optionally add a test where a stale entry at the target is not the token a later save expects.

## Rule check FR-18
| Rule | Verdict | Evidence |
|---|---|---|
| BASE (TDD red→green) | pass | notes list 4 tests red on base and 1 red before the from==to guard; the targeted run here passes 10/10 |
| BASE-10 related tests only | pass | vr-remote suite and the guard only |
| BASE-25 guard run | pass | notes: guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` through run-heavy, run 2 exit 0 after rustfmt on the 2 own files |
| BASE-38 formatter on own files | pass | rustfmt on fs.rs and fs_conformance.rs only; the commit touches only these 2 files |
| BASE-50/51 throwaway in qa-artifacts, mutation copy restored | pass | notes: qa-artifacts/FR-18/fs.rs.fixed, restored, cmp ok; the worktree is clean at 29460d7 |
| COST (heavy work through run-heavy, nothing left running) | pass | notes; no dist build |
| SEC-R14 conflict check never weakened | pass | the token keeps inode, mtime and sha; the changed-after-rename test asserts `ChangedOnDisk`; failed rename keeps the entry; stale target entries are dropped, never reused |

APPROVED
