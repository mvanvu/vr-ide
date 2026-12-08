# Review FU-SEC — accounts folder by identity (code + security, by reading, USER-20)

Scope: `git -C /home/vu-dev/DEV/vr-ide/.claude/worktrees/ws2-fu-sec show 5122dbf` (private.rs, file_index.rs, tree.rs, project.rs, accounts.rs, README.md; 07_features_vi.md is a team doc). Notes: 04_dev_FU-SEC.md. I ran no cargo and wrote no project file.

Verdict: **APPROVED** — nit 2. Runtime is unverified (batch mode): the gate must run `remote_ai_tests::qc_s8a` (strace spy) and the vr-core `private::` tests.

## Findings

[nit] crates/vr-core/src/private.rs (`Skip::under`) / README.md:1440 — the documented gap (the accounts folder itself bind-mounted at X, walked from above X) can be closed without a per-entry stat
`readdir` of X's parent reports the covered inode, so `hides_entry` cannot match X. The gap is acceptable: making that mount needs root or a deliberate user act, and a root at or under X, an open under X and a listing of X are all refused through `under_id`. A cheap deterministic close: in `Skip::under`, read `/proc/self/mountinfo` once. For each mount whose source device equals a protected folder's `st_dev` and whose root field equals that folder's path inside its file system, add the mount point to `dirs` when it lies under the root.

[nit] crates/vr-core/src/private.rs (`id_of` / `hides_entry`) — identity on overlayfs without `xino`
Overlayfs without `xino` reports one overlay `st_dev` for directories together with the inode of the upper or lower directory. If the accounts folder lives on such an overlay (vr-ide inside a container), another directory there can share its `(dev, ino)`. That folder is then hidden or refused, and `Folder::still` confirms the match because the ids really are equal. Also, `readdir` `d_ino` can differ from `st_ino` there, so the second-mount match can miss. Both are a false refusal or the pre-FU behaviour, never a new leak. Informational: say it in the README sentence, or accept it.

## Checked and fine
- **No regression.** Spellings still refuse a path the old code refused:
  - `is_private` keeps the lexical hit and the canonical hit and only adds the identity test after them.
  - `Skip::under` maps a superset (written + canonical forms × `real(root)` + `clean(root)`), including `whole`.
  - Every walk calls `hides_entry`, which checks `dirs` by spelling first.
  - The tree keeps its symlink `is_private` check.
  - A written-form `dir` that the walk cannot reach (a link in the written path) is harmless.
- **dev/ino logic.**
  - `id_of` uses `symlink_metadata` (lstat, no follow), compared with the id taken by lstat of the protected folder. A bind mount shares the source superblock, so its `st_dev` is equal, and a mount of an ancestor exposes the folder with its real inode below the mount point.
  - `DirEntry::ino()` / `DirEntryExt::ino` is only a prefilter; a hit is confirmed by lstat of the entry (`dev` + `ino`), then `Folder::still` re-lstats the protected folder (inode-reuse guard).
  - btrfs subvolumes have distinct anonymous `st_dev`, so a subvolume root inode of 256 elsewhere cannot match.
  - `made()` is called with `accounts_dir(state)`, which is the protected spelling. Otherwise the id is filled at the first by-name hit.
- **Remote-testkit rule.**
  - A check of another path stats only that path's existing ancestors (`under_id`), stopping at the first missing part or hit.
  - The protected folder is stat'ed only at `protect` (first time), in `made`, on a by-name hit (`fill`, the folder itself, not inside) or on an identity match (`still`).
  - A server walk never matches the local folder, so the qc_s8a spy should see nothing. Confirm at the gate.
- **Locks.** `is_private` and `Skip::under` drop the read lock before `under_id`/`matches`, which take it again themselves, so there is no nested read on a std `RwLock`. The `hides_entry` `dirs` branch only takes a `Mutex` under the read lock.
- **Cost per walk entry.** One `Vec` equality per `dirs` entry, plus one `u64` compare per known id against `d_ino`, with no syscall. An lstat happens only on an inode hit. `is_private` (opens and symlink entries) adds a few ancestor lstats. An empty list costs nothing.
- **Seam.** `through_alias` and `ALIASES` are `#[cfg(test)]` in vr-core only. `cfg(test)` is not set when vr-core is built as a dependency of vr-ide's tests, or in release builds, so it cannot leak.
- **Stated gap.** Acceptable under SEC-16 (see nit 1). The README is narrowed to what is covered.

## Files read
| File | Status |
|---|---|
| crates/vr-core/src/private.rs | read (whole new version; test module header and seam) |
| crates/vr-fs/src/file_index.rs | read |
| crates/vr-fs/src/tree.rs | read |
| crates/vr-search/src/project.rs | read |
| crates/vr-ide/src/ai/accounts.rs | read (create → made) |
| README.md | read |
| .ai-dev-team/workspace/07_features_vi.md | skipped — team doc, not code |

## Rule check FU-SEC
| Rule | Result | Evidence |
|---|---|---|
| SEC-16 | pass | identity added inside the one guard; a second mount of an ancestor is refused in walks, listings and opens; the mount-of-the-folder-itself gap is documented (nit 1) |
| SEC-19 | pass | nothing inside the folder stat'ed by checks; the folder itself only at protect, made, a name hit or an id match |
| SEC-R19 / remote | pass (gate) | server-side walks stat only their own ancestors; qc_s8a spy to confirm at the gate |
| USER-13 | pass | enforced by code at the shared guard; consumers only pass `d_ino` |
| USER-20 | pass | two cargo checks (the first failed to compile, the second verified the fix); reviewer ran none |

APPROVED FU-SEC — FINDINGS 2 (nit 2)
