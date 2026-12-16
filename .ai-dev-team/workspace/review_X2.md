# Review X2 (a317693d, base aef70637) — CHANGES_REQUESTED
(Written by the leader from the reviewer's hand-back message; the reviewer did not write this file.)

## Findings
- [major] crates/vr-ide/src/commands/explorer.rs:4269 and :4315 — auto reveal gives up for good when a remote listing is late. auto_reveal sets `revealed = Some(at)` before revealing; reveal_quiet → tree.expand(parent) returns Ok on a slow listing (WouldBlock branch ~905, folder marked open, no children); reveal_quiet finds no node in children.get(parent) and returns silently. The late answer arrives but `revealed` already equals the file → never retried until the user switches files or hides/shows the panel; tree half opened, no selection. Suggested fix: reveal_quiet reports done / stopped-for-good (ignored, excluded, unlisted, unreadable) / waiting (parent has no children yet and is_pending or owed); set `revealed` only on done or stopped-for-good; test with a late section listing: file selected after the answer.
- [minor] read_chain / compact_chain — a local folder whose only entry is a symlink to an ancestor is followed 64 levels (MAX_CHAIN) → a 64-segment row name. Skip local symlinks in a chain as remote already does.
- [minor/note] read_chain on a remote tree reads each level synchronously (N latencies on the UI thread for a chain of N; stops at the first late answer). Realistic chains 3–6 deep → note for the report.

## Checked and fine
Commands on compact rows act on the last folder; Left → parent of first_path; cursor/selection via stands_for; git roll-up from first_path; reveal never touches focus, once per active-file change, stops at ignored/node_modules/bower_components, per place; Collapse All per tree, headers/add rows untouched, two stages; guides correct, clipped; settings via apply_settings/set_compact; changed old tests not weakened.

## Rule check
| Rule | Status | Note |
|---|---|---|
| BASE-9 | pass | names via display_name/sanitize; actions stay in the row's place tree |
| BASE-2 | pass | existing paths reused; Row gains one field |
| GOLDEN | pass | 124 snapshots script-checked: 399 cells blank → │, 0 other |
| REAL | pass | indent_guide tokens reused; no new column |
| EASE | pass | no focus steal; honours manual close |
| USER-5 | pass | ctrl+left once, [explorer] only |
| USER-21 | pass | no names |
| USER-22 | n-a | nothing removed |
| USER-25 | pass | one line per feature |
| USER-26 | pass | VS Code values cited |
| design_taste | pass | dim guides in existing indent |

CHANGES_REQUESTED

## Re-check R1 (c787611e)
Earlier findings
- [major] late remote listing gives up: CLOSED. explorer.rs reveal_quiet now returns Option<PathBuf> (`tree.is_pending(parent).then(..)` when the next node is not listed); `revealed` is set once, `reveal_wait` carries the folder; the rerun starts from the top and finishes. Wait cleared: active file change (else-branch sets `reveal_wait = None`); folder closed by hand (`!open` -> cleared, return); unreadable/excluded folder (not pending -> `open && waiting` false -> cleared, one rerun finds no children and returns None, `expand` does not re-read an open folder); workspace/root removal (`tree_of` None -> (false,false) -> cleared). While `open && waiting` the loop turn returns before any read or select: no busy re-read.
- [minor] local symlink loop in chain: CLOSED. read_chain and compact_chain accept only `NodeKind::Dir`; test a_symlinked_folder_never_joins_a_chain covers the a<->b loop.
- [note] remote chain = N synchronous reads: unchanged, report item only.

New findings
- [minor/uncertain] USER-26 on "links never compacted": the dev note says VS Code shows a link as its own row. I could not confirm this from VS Code source here; as I recall, a symlink to a folder has isDirectory true in VS Code's explorer model and resolveSingleChildDescendants / the compression rule do not exclude it, so VS Code may compact it. The code is safe (no loop) and the decision is recorded as D? (X2); the claim "VS Code shows a link as its own row" should be re-checked against explorerModel.ts / explorerViewer.ts, or reworded as "vr-ide choice (avoids loops)". Not blocking.
- One pending-stuck edge: if the place stops being live while waiting, `reveal_wait` is cleared and the reveal is not retried (same as the old behaviour; not a regression).

## Rule check X2 (R1)
| Rule | Status | Note |
|---|---|---|
| R0 major | pass | late listing finished, tests red->green per notes |
| R0 minor | pass | links never join a chain |
| BASE-9 | pass | no hang or half state; wait dropped on every exit path |
| GOLDEN | pass | notes: snapshots changed none; diff touches no snapshot files |
| USER-26 | uncertain | symlink-compaction claim not verified against VS Code source (minor) |
| USER-21 | pass | no names added |

APPROVED
