# Review FIX5-ROW (first review, fe)

Commit 17c75569 (parent 1905e7d8), worktree `.worktrees/fix5-int`. Verdict: **APPROVED** (no blocker or major, 2 minor). Nothing was built or run; `rule-checks.sh comments` only.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/commands/explorer.rs | read |
| crates/vr-ide/src/commands/explorer_ssh.rs | read |
| crates/vr-ide/src/explorer_tests.rs | read |
| crates/vr-ide/src/remote_lifecycle_tests.rs | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_reconnecting_en_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_reconnecting_en_160x48.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_reconnecting_vi_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1e_reconnecting_vi_160x48.snap | read |

## Findings

### [minor] crates/vr-ide/src/commands/explorer.rs:1143 - the cursor can miss the connection row when the view learns of the drop before the section does
Scenario: the cursor is on a folder of an SSH place. The supervisor sets `Stalled` after `remote::tick` drained its events but before `ssh_conn::lifecycle::follow_links`, which reads `Remote::state` directly. `show_section` then gets `Failed(Offline)` while `section.live` is still true: the folder rows go, `row_of_down_place` returns `None` (it asks for `!live`), and the cursor falls back to the old index and can jump to the first LOCAL folder. The next tick does not bring it back. The window is within one tick, so it is rare. Found by reading, not reproduced.
Fix: in `row_of_down_place`, move when the place is not live **or** its connection's state does not list a tree (`!s.live || !lists_tree(&c.state)`). A test can set a `Failed` view while the section is still live.

### [minor] crates/vr-ide/src/explorer_tests.rs (section banner of the new tests) - decision ID in a comment (BASE-6)
Scenario: `// ---- a place that is down shows only its connection's row (D-FIX5-5) ----` carries a run's decision ID.
Fix: drop `(D-FIX5-5)`.

## Answers to the brief's questions
- **States**: failed, reconnecting and idle with a kept place draw the row and status only. A failed retry keeps `refill` (it is taken only when a connect reaches the server), so the place stays owned. An edited rebuild goes through `retire_link`, which marks the place disconnected at once. Removed or disconnected places leave the window. A store refusal hides a down connection, so its roots show, as the leader ruled.
- **Cursor and selection**: a LOCAL cursor is matched by place and path as before, so it is not disturbed. The new fallback applies only when no row of the cursor's place matched. The selection on a down place is cleared; a stale anchor is dropped by the next move from the connection row (it is an SSH row, so it does not extend).
- **Click and keys**: the down row is a section row, so a click runs the state's action and file commands give the offline notice. `lists_tree` has one other caller (`ssh_click`), and it is consistent.
- **Reconnect**: `expanded` survives the drop and is re-read; covered by `a_down_connection_shows_only_its_row`. Two places at once are covered. The Explorer has no name filter; folder search and auto reveal already require a live section.
- **Older tests**: brought to D-FIX5-5 only. The removed checks (folder rows by name, the `missing` mark on the row, Enter on a folder of a disconnected place) have no row left to act on; `missing` is still asserted on the tree's roots. The s1e snapshot assertion is now stronger (both states).

## Notes (not findings)
- The S1-e drawing in `02_ui-spec-ssh2.md` still shows `▾` with a tree for reconnecting and says the tree stays listed. The amendment at the top overrides it; the build draws `▸`.
- Uncertain, older behaviour: an entry listed as invalid has `place: None`. If its place were still kept, the roots would show although a connection row exists. That needs a hand-edited store file; not traced further.

## Rule check TFIX5-ROW
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 8 files, all about rows of a down place and its cursor |
| BASE-2 | pass | no public signature or contract changed |
| BASE-3 | pass | notes: 4 of the first 5 tests red before the fix; real-link test red with the old explorer.rs |
| BASE-4 | pass | notes: 325 and 609 tests passed, fmt and clippy ok |
| BASE-6 | fail | decision ID in the new test banner (minor above); `rule-checks.sh comments` printed `BASE-6 ok` (no task base, so it did not judge the commit) |
| BASE-9 | pass | no new input, I/O or secret |
| BASE-16 | pass | `push_ssh_rows` extended; no existing helper finds a connection row by id for `rebuild` beyond inline `position` calls |
| BASE-25 | pass | notes: fmt and clippy lines |
| BASE-32 | pass | D-FIX5-4: no reconnect added; D-FIX5-5: rows and tree as decided; leader's ruling kept (`a_down_place_without_a_saved_connection_keeps_its_root_rows`) |
| BASE-37 | pass | `a_dropped_link_leaves_only_the_connection_row` kills a real link; no real server, stated in the notes |
| COST-10 | pass | notes: related filters, remote_guard, ssh_sources; skipped e2e named with reason |
| COST-15 | pass | 4 snapshots changed once, diffs match the intent |
| COST-30 | pass | all 8 files covered |
| COST-31 | pass | `## Failure cases` and `## Self-review` in the notes match the diff |
| USER-21 | pass | new tests use example.com, devbox, build-01 |

n-a: BASE-7 (commit is the leader's) · BASE-8 (no dependency) · other BASE and COST rules are self-attested or not exercised by this diff.

## Re-check quick pass 1

Commit dee84312 (parent 925923c6, the team/fix5-sc merge, reviewed on its own). Verdict: **APPROVED**, both minors fixed, no new finding. Nothing was built or run.

| File | Status |
|---|---|
| crates/vr-ide/src/commands/explorer.rs | read |
| crates/vr-ide/src/explorer_tests.rs | read |

- Cursor: `row_of_down_place` now returns `None` exactly when the tree is drawn (`live && lists_tree`, the negation of the filter in `push_ssh_rows`). Otherwise the owned place has no row of its own, so no drawn row is skipped. It is still reached only after no row of the cursor's place matched; a LOCAL cursor has no section and a place without a connection returns `None`, as before.
- The new test sets a `Failed` view while the section is live, which is the reported window.
- `NoSecret` after the merge (read in `explorer_ssh.rs`, not part of this diff): `lists_tree` is `Connected` only, `has_status` covers every `Failed`, and the plan and status forms have their `NoSecret` arms.
- Banner comment: decision ID removed.

| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 2 files, only the two minors |
| BASE-3 | pass | notes: new test red first (left 1, right 5) |
| BASE-4 | pass | notes: 326 passed, fmt and clippy ok; remote_guard left to the final gate |
| BASE-6 | pass | banner fixed; the new comments are one line each with no history |
| COST-10 | pass | notes: related filters rerun after the last edit |
