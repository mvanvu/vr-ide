# Review LT-FRESH (c4768512, base e756ea2f)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

[minor] crates/vr-ide/src/remote_explorer_tests.rs:897-905 — the reworked check-answer test now relies on a time window for its "no chain" oracle
Scenario: the old version fed both `Modified(root)` events in by hand and counted re-reads with no timing involved. The new version heals the link and runs `drain_for(&mut app, 500)`, which assumes the late re-read's own announcement arrives within 500 ms. On a loaded runner it can arrive later. The test then passes without that announcement ever reaching the `owed` arm, so deleting the `owed` arm (explorer.rs:2012), which keeps a slow link from re-reading the same folder over and over, would go unnoticed. The test never fails falsely; it just stops guarding anything. The same 1000 ms "settled folder is not read again" tail in the new tests (:1076, :1140) has the same weakness, but those tests have their own main oracle.
Fix: after `fx.handle.heal()`, call `let held = held_until_announced(&app, &root);`, apply the held events, run `app.drain_fs_events()`, then `assert_eq!(reload_count() - before, 1)`. The count then depends on the announcement being delivered, not on a deadline.

No blocker or major findings.

### Concurrency walk (summary)
- **Pending decision.** The pending path no longer depends on timing: `waiting = checking || (stale && !fin)` (explorer.rs:691). The only elapsed-time value left, `late`, goes to `empty_root` (:676). That only picks a check wait of 0 or ROOT_CHECK_WAIT, and the root then stays pending until the check's own answer arrives (`checks_root` keeps `flush` running).
- **`owed` always matches a real notice.** `owed` is set only on a `Stale` or `WouldBlock` answer. Each of those registers a notice in fs_cache (fs_cache.rs:222-230; a slot always exists while the result is not in, because both are written under the state lock). Every `Modified` arm that `owed` reaches removes it. `WouldBlock` comes only from `Answer::Pending` (fs.rs:1278). There is one bit per folder, and notices are at least one per bit, so an extra notice costs one extra re-read and is never lost.
- **No lost update in any order** of {late listing, own-folder `Modified` R, cache notice N, root check answer}:
  - R and N in one drain, either order: the first is taken as the announcement (pending arm) or dropped (`owed` arm). The second lands on the `expanded` arm and sets `touched`, so a late re-read is not final.
  - R in its own drain, N still unfired: the re-read gets `early`, so the folder stays pending.
  - R in its own drain, N already fired but queued: the re-read is `Stale{early:false}` and final, and registers N2. The queued N then takes `owed`, and N2 re-reads through the `expanded` arm. Every ask after R waits for a fetch that starts after the ask (`next` has not started, or a new stream starts), so the last re-read reads the folder after the change.
  - Root check answer: `fin` ignores `early` (:672), and `late_answers` re-reads the root on the notice. The same walk holds there.
- **Chains stay bounded.** `early` is true only if another late ask came between N firing and the re-read. Two trees on one folder settle within 2 rounds. The `owed` arm ends the chain that a final stale listing would otherwise start.
- **Pruning.** `owed` is pruned beside `pending` in set_roots :593, collapse :892, reload error :921, live flip :1205 and under_missing :1239. `touched` is not pruned at collapse, reload error, live flip or under_missing, but `flush_dirty` clears it every pass (:2093, :2077). That behaviour predates this task and has no effect.
- **The reworked test still guards what it guarded.** The oracle (exactly 1 re-read, not pending, not missing) is unchanged. The second announcement is now the real one and is dropped by the `owed` arm instead of the "known" arm. On the old setup, a listing measured as late was Fresh, so a hand-fed `Modified` would rightly hit the `expanded` arm. That makes the setup change necessary, not a weaker oracle.

## Files read
- `git show c4768512` (all 5 files)
- crates/vr-remote/src/fs_cache.rs:57-330 (list, slot/notice, spawn)
- crates/vr-remote/src/fs.rs:100-160, 1222-1290 (kind_of, children)
- crates/vr-remote/src/watch.rs:40-120 (Hub broadcast/dispatch)
- crates/vr-fs/src/place.rs:240-260, 505-530 (PlaceFs::children, same thread)
- crates/vr-ide/src/commands/explorer.rs:560-960, 1080-1100, 1190-1250, 1940-2100
- crates/vr-ide/src/app.rs:2055-2075, 2274-2315 (event drain, no dedup)
- crates/vr-ide/src/remote_explorer_tests.rs:120-150, 636-730, 830-905; explorer_tests.rs:18-31
- $TEAM_WS/04_dev_LT-FRESH.md; qa-artifacts/LT-FRESH/{f-*,l-copy1,mut-early*,red-early}.log (result lines)

## Rule check LT-FRESH
| Rule | Result | Evidence |
|---|---|---|
| Row finding (review_LT-LIST (b)) | pass | Watcher probe: 3 of 17 operations report Modified(dir), so the finding is major. explorer.rs:691 decides pending from `take_listed`. `..._not_pending_however_long_it_took` and `..._folder_replaced_on_the_server_is_read_again` failed on the base and pass now (red-ide.log). |
| BASE-16 | pass | `Listed` exposes the cache's existing `Answer` kind. No logic duplicated. `WorkspaceFs` unchanged. |
| BASE-51 | pass | Red runs before the code change: red-ide.log (5 failing) and red-early.log. Mutating `early=false` fails 3 tests (mut-early*.log). Backups are in orig/. One test oracle depends on timing (minor above). |
| BASE-38 | pass | f-fmt.log and clippy exit 0. rustfmt ran on the changed files only. |
| D-NOAI-15 | pass | No task ids or history wording in the code, comments, test names or commit subject (grep of the added lines). |
| USER-21 | pass | Test data `src`, `box`, `incoming`, `y.txt`, `decoy.txt`. No private names. |

APPROVED

## Quick pass 1 re-check

Scope: `git show 872497f0` (remote_explorer_tests.rs, +5/-1; author mvanvu, no AI trailer).

Finding [minor] remote_explorer_tests.rs:897-905 (timed "no chain" oracle): **closed.** The test no longer runs `drain_for(500)`. It now calls `held_until_announced(&app, &root)`, applies the held events and runs `app.drain_fs_events()`. That drain applies the events and flushes in the same call, so any re-read the announcement starts happens before the `assert_eq!(.., 1)`. The count now depends on the announcement being delivered, not on a time window: if the `owed` arm were missing, the announcement would take the expanded-folder arm and the count would be 2. That matches the developer's red run at :904. The run had no log saved under qa-artifacts/LT-FRESH/qp1/; I checked the claim by tracing the code, not from a log. `held_until_announced` has its own 10 s assert, so a missing announcement fails the test loudly and never passes silently.

The :1076/:1140 tails are left as they were, and that is accepted. They are the second check in tests whose main check is decided without time, and the developer's reason (they check that a settled folder is not read, not a chain after an announcement) holds.

No new findings. The oracle is unchanged (exactly 1 re-read, then not pending, not missing).

## Rule check LT-FRESH
| Rule | Result | Evidence |
|---|---|---|
| Row finding | pass | No production code changed in this pass. The earlier walk stands. |
| BASE-51 | pass | Disabling the `owed` arm turns the test red at :904 (developer notes; my code trace agrees). The backup was copied back and is identical. |
| BASE-38 | pass | rustfmt --check clean on the changed file (notes). |
| D-NOAI-15 | pass | No task id or history wording in the added lines or the commit subject. |
| USER-21 | pass | No names added. |

APPROVED
