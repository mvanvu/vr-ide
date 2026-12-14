# Review LT-ANNOUNCE (63bf48d4 on 239f4861, explorer.rs +17/-3, remote_explorer_tests.rs +108)

## Findings

[minor] crates/vr-ide/src/commands/explorer.rs:580: `set_roots` prunes `dirty` (and `announced`) to the kept roots, but it does not prune `touched`.
Scenario: a root is dropped between `note_event` and `flush`. For example, an `apply_fs_event` in the same drain triggers a root change. `dirty` loses the folders under that root, so `flush` can return early at :2025 and `touched` keeps them until the next flush that has dirty folders. Nobody can see the effect: those paths are outside every root. Only one corner gets a single extra re-read: the same root comes back, its root check is announced, and the re-read is late. No row is lost and no chain starts.
Fix: add `self.touched.retain(|p| kept(p));` next to `self.dirty.retain` at :580. That keeps `touched` on the same lifecycle as `dirty` on every path.

No blocker or major findings.

Ruling on the Rescan deviation: **accepted.** A `Rescan(dir)` stands for changes the helper folded away, so it is a superset of Created/Removed/Renamed. A late announced listing kept from before it can miss the same rows. Leaving Rescan out would keep the lost update in exactly the busy (flood) case. Its `touched` set equals its `dirty` set (expanded folders under or above `dir`), so it re-reads nothing extra. The only change is that such a folder stays pending until an announcement made after the rescan, and that announcement is bounded by events. It has its own test, which is red under M2.

Trace of the main path. The announcement `Modified(src)` (pending arm :1958, `announced`) and `Created(src/y)` (`touch`, `dirty` + `touched`) arrive in one drain, in either order. `flush_dirty` → `reload(src)` → `list` is late with `fin = announced.remove && !touched.contains` = false, so `src` goes back into `pending` (:667). The late ask's cache notice is tied to a fetch that starts after the ask (LT-LIST). It hits the pending arm, and that re-read is final because no event came in its drain, so `y` shows. Event order cannot matter: no arm reads `touched`, and it is read only in `list` after the whole drain. `announced.remove` is the left operand, so it always runs; there is no short-circuit leak of `announced`.

Root-check path (BASE-32): `take_root_answers` does not touch `touched`. A root that is both checked and touched in one drain gets a non-final re-read. Its notice starts at most one new check (`empty_root` with `waited = late`), and that check settles through the existing `late_answers` single re-read. The path stays bounded, and the LT-ROOT oracle is not reached without events.

Out-of-scope note (developer, H2): a touched folder whose re-read was measured late but came back Fresh now stays pending with no notice, like every non-announced late listing already does. The rows shown are correct. This is already row LT-FRESH (which depends on LT-ANNOUNCE), so it is not re-filed.

## Files read
- `git show 63bf48d4` (whole diff), `git diff --stat 239f4861 63bf48d4` (0 removed lines in tests), commit author/message
- crates/vr-ide/src/commands/explorer.rs: 415-430, 560-700 (`set_roots` prune, `list`), 700-720 (`empty_root`), 750-772 (`take_root_answers`), 856-910 (`collapse`, `reload`, `reload_all`), 1170-1215 (section live switch / missing prune), 1337-1352 (`on_place_event`), 1914-2052 (`note_event`, `flush`, `flush_dirty`)
- crates/vr-ide/src/app.rs: 2054-2064 (`handle_fs_event`), 2275-2330 (`drain_fs_events`, `apply_place_event`)
- $TEAM_WS/04_dev_LT-ANNOUNCE.md, review_LT-LIST.md (a)/(b), 02_tasks-noai.md rows LT-ANNOUNCE/LT-FRESH, decisions.md D-LT-1

## Rule check LT-ANNOUNCE
| Rule | Result | Evidence |
|---|---|---|
| LOST-UPDATE | pass | explorer.rs:640, `fin = announced.remove(dir) && !touched.contains(dir)`: a late listing of a folder touched in the same drain is never final, and `touched` is filled by every arm that dirties a folder because of a change (`touch` :1937-1946, Rescan :1996). Five tests cover Created in both orders, Renamed, unknown Modified and Rescan. They are red on HEAD at :943 "the change in src was lost" (red.log). M1 (order-dependent) and M2 (no Rescan) are each caught (red-mut.log). |
| LIFE | pass (1 minor) | `touched` is inserted only together with `dirty` and only for expanded folders, so it is bounded by `expanded`. It is per tree (no leak across sections), cleared in `flush_dirty` :2051 and for a section that is not live :2035, and a removed section drops its tree. Events are always followed by `flush` in the same call (app.rs:2290, :2057), so `touched` is empty between drains. Gap: the `set_roots` prune (finding above). `collapse` and the missing prune do not prune `dirty` either, and are covered by the next flush. |
| Oracles not loosened | pass | Test file: 108 lines added, 0 removed. The 2 s bound, the LT-ROOT `announced > 0 && reads == 1` oracle and `rereads_a_late_listing_once_per_announcement` are unchanged and pass: 34/34 ×3 and 2 copies at once (notes). |
| No re-read chain | pass | A non-final re-read waits for one notice, whose re-read is final unless a new event touched the folder in its own drain, so re-reads are bounded by watcher events. Each new test asserts 0 re-reads in 1 s after it settles. |
| BASE-32 (LT-ROOT, D-LT-1) | pass | Late asks are still Stale(last) or Pending. The root-check path is traced above: bounded and settled through `late_answers`. The LT-ROOT tests are unchanged and pass. |
| USER-13 | pass | Code decides finality from the set. No model or user decision. |
| USER-21 | pass | Test data `src`, `old.txt`, `y.txt`, `main.rs`, `a.txt` and generic comments. No other project, host or account named. |
| Rescan deviation | accepted | See the ruling above. |

APPROVED

## Re-check quick pass 1

Scope: `git diff 63bf48d4..c7fd3837` (explorer.rs +18/-0, one commit, author mvanvu <mvanvu@gmail.com>, no AI trailer).

Finding [minor] explorer.rs:580 (`touched` not pruned in `set_roots`): **closed.** explorer.rs:583 adds `self.touched.retain(|p| kept(p));` between the `announced` and `root_checks` prunes. It uses the same `kept` closure (:565, `now.iter().any(|r| p.starts_with(r))`) as `expanded`, `children`, `filtered`, `dirty`, `pending`, `announced`, `root_checks`, `root_answers` and `late_answers`. It is not inside the `sel_place`/`copied_place` guards, which is correct: `touched` is per tree, like `dirty`.

Test `touched_tests::set_roots_keeps_touched_folders_only_under_the_remaining_roots` (explorer.rs:3977-3992): it sets roots a+b, inserts `a/src` and `b/src`, then drops b and asserts `touched` is exactly `[a/src]`. On 63bf48d4 `touched` keeps both entries, so the `assert_eq!` against a one-element vec fails. The result is deterministic despite HashSet order: after the fix one element is left, and without the fix the length differs. This agrees with the developer's red/green note.

No other behaviour change: the only non-test line is the retain. `touched` is read only in `list` (:641) and is cleared in `flush` / `flush_dirty`, so dropping out-of-root entries can only remove the stale corner described in the finding.

Placement: `touched` is a private field of `commands::explorer::Explorer`. `explorer_tests` is a crate-level sibling (lib.rs:63), so it cannot reach the field. In-file `#[cfg(test)] mod` blocks already exist in commands/find.rs:922, cleanup.rs:1539 and registry.rs:70. Acceptable.

D-NOAI-15: the test has no comments. Its name and the commit message carry no task id and no history wording.

No new findings.

### Files read
- `git diff 63bf48d4..c7fd3837`, `--stat`, `git log` (author/subject)
- crates/vr-ide/src/commands/explorer.rs: 555-590 (`set_roots` prunes), grep of `touched` uses and `cfg(test)` sites, 487 (`Explorer::new`)
- crates/vr-ide/src/lib.rs:63,95 (test module placement, via grep)

## Rule check LT-ANNOUNCE
| Rule | Result | Evidence |
|---|---|---|
| LIFE | pass | explorer.rs:583 `touched.retain(kept)`. `touched` now follows the same lifecycle as `dirty` on root change. The earlier minor is closed. |
| Test proves the fix | pass | explorer.rs:3982-3991 fails on 63bf48d4 (2 entries vs 1) and passes on c7fd3837. |
| Oracles not loosened | pass | 0 removed lines. Existing tests unchanged. |
| No scope creep | pass | 1 production line + 1 test module. Nothing else changed. |
| D-NOAI-15 | pass | No task ids and no history wording in the code, test name or commit subject. |
| USER-21 | pass | Test data `/ws/a`, `/ws/b`, `src` only. |

APPROVED
