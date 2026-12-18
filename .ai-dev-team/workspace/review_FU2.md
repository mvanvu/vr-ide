# Review FU2 (ffd2f2cb, by reading, no cargo)

No blocker or major finding.

- [minor/uncertain] explorer.rs auto_reveal (first branch) — if the wait folder is not in `expanded` while the place is offline (a section never read before the drop), `!open` clears the wait and `revealed == at` stays, so the file is not revealed after the reconnect. Not reachable for a file opened through that place (its root was read first). Fix if wanted: keep the wait while `!reveal_live` before testing `open`. This would also keep a wait the user closed by hand while offline, so it needs care and is not required.
- [note] created() sets `revealed` to the active file for any new folder, also when `explorer_auto_reveal` is off (harmless) and when a late SSH answer arrives after the user switched files before the next tick (that one file is not revealed once). Accepted: the same tick order applies to the local path.

## Files read
git show ffd2f2cb; explorer.rs auto_reveal, reveal_quiet, reveal_live, created, take_side_column, sync_places, tree_of, root_for; remote_explorer_tests reveal_on_a_held_link; 04_dev_FU2.md; review_X2.md.

## Rule check
| Rule | Status | Evidence |
|---|---|---|
| (1) wait survives offline | pass | `open && (waiting \|\| !reveal_live)` returns before any read or select; each turn is two set lookups, no busy loop. sync_places keeps `expanded`; the flip to live sets `loaded=false`, so the next sync re-reads the roots and the open folders (`first`). The wait folder is pending, then answered, then `reveal_quiet` selects the file. |
| (1) clears kept | pass | file change: else-branch clears; folder closed by hand: `!open` clears; unreadable folder: not pending and live, one quiet rerun gives None; removed place or root: `tree_of` None or not expanded, so `!open` clears |
| (2) new folder cursor | pass | `revealed` is set to the active file and the wait cleared after `select_path`; the next tick returns at `revealed == at`; a later file change reveals as before |
| (3) D-UX4-16 / EASE-4 | pass | `take_side_column` and the focus branch of `created()` unchanged; no k/r route added; D-UX4-30 untouched |
| (4) tests red on de493e56 | pass | new-folder test: base leaves `revealed` None, the tick reveals guide.md and moves the cursor. Reconnect test: base clears the wait on a not-pending open folder. Offline-start test: base sets the wait to None. No existing test edited. |
| BASE-20 | pass | inline `live` moved to `reveal_live`; nothing else removed |
| USER-20 | pass | review by reading, no cargo run |

APPROVED FU2

## Re-check QP1 (a118d225, by reading)
- Minor closed: the wait is kept while the place is offline and the folder lies under a non-missing root (`rooted && !reveal_live`), open or not. A section never read (root not in `expanded`) no longer loses the wait; after the reconnect `sync_places` reads the root and the reveal carries on.
- Clear paths unchanged: a live place gives `(open && waiting)` as before, so closed by hand (`!open`), unreadable folder and file change clear as before. A place or root removed or missing gives `rooted` false, so the wait clears. A folder closed by hand while offline is kept until the reconnect, is then not in `expanded`, and clears through `!open`; nothing is reopened (only the root, by the reconnect's own first read).
- No busy loop: the offline turn returns before any read or select (a few lookups). A given-up link holds the wait until Retry, as before.
- New test `remote_explorer_auto_reveal_on_a_section_never_read_waits_for_the_reconnect` is red on ffd2f2cb: turn 2 sees `open` false, sets `reveal_wait = None`, and the `Some(root)` assert fails. No existing test touched.

APPROVED FU2
