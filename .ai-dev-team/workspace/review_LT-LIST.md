# Review LT-LIST (ef27e737 on 16ee2505, crates/vr-remote/src/fs_cache.rs)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

[minor] crates/vr-remote/src/fs_cache.rs:288-300: on a thread spawn failure, Busy is stored after the state lock is released.
Scenario: `slots.remove(&key)` drops the state lock before `*lock(&f.result) = Some(Err(Busy))`. If a joiner's wait ends in that window, it takes the state lock, finds no result and no slot, and skips registering its notice. It then returns Stale/Pending, and the folder stays pending with no announcement. With the explorer's `LIST_WAIT` this cannot happen in practice. A joiner can only join between the slot insert and the failed `spawn`, which takes microseconds, so its 300 ms wait cannot expire in the window. Only a zero-wait caller could hit it.
Fix: store the Busy results while the state lock is still held. The lock order state → `result` matches the fetch thread, so this adds no deadlock risk. Then notify and run the notice after the lock is released.

No blocker or major finding in the diff.

Checked and holding:
- **LOST-UPDATE, in time:** an ask made while a stream runs either joins or creates `slot.next`. That fetch starts only after the running stream ends, so it starts after the ask. A Fresh answer therefore always comes from a stream sent after the ask.
- **LOST-UPDATE, late:** `need` is the highest fetch seq any late ask waits on. The notice runs only when that fetch (or a later one) ends, inside the same state-lock section as `remember`. Per key, fetches run one after another on one thread, so `last` is at least as new as that fetch when the announced re-read takes Stale. Exception: a non-Rpc error keeps the older `last`. That predates this diff, since the old code also ran the notice on error.
- **Locks:** the order is state → `fetch.result` at :215-219 and in the thread at :255-263. The wait loop holds only `result`, and notices run outside both locks. On spawn failure the notice runs on the caller's thread, and `hub.broadcast` takes only the watch hub lock, which `children` does not hold. I found no deadlock.
- **Bounds:** each key has at most one running fetch and one queued fetch, and one thread while its slot lives. Notices are replaced, never stacked. Caps, `LIST_WAIT`, `LIST_DEADLINE`, `fetch` and `forget_root` are unchanged. A Run holds a `Session` clone (a weak handle), and a reconnect changes `Key.generation`.

Notes (not findings):
- **Latency:** a re-read made while a stream runs now waits for the rest of that stream plus one full stream (worst case on a hung link: 2 × `LIST_DEADLINE` before the announcement). This is the price of correctness. The developer measured write → rows at ≤ 428 ms at load avg 74.
- **`forget_root` leaves `slots`, as `inflight` was left before:** a stream still running for a closed root stores its listing under a root id that can be handed out again. A new ask no longer takes that stream's answer, which is better than the old join. The stale `last` entry predates this diff and belongs on its own row.

## Developer's out-of-scope notes

**(a) Late announced re-read taken as final while a watcher event dirtied the folder in the same flush: real defect, major, predates this diff.**
Scenario: one drain brings both an announcement `Modified(d)` (explorer.rs:1947-1953 inserts `announced`) and `Created(d/x)`. The flush's re-read of `d` is late and takes Stale(`last`), whose stream ran before x existed. It counts as final because explorer.rs:657 treats `late && announced` as final. Its own notice then fires `Modified(d)`, which hits the known-path arm, and x stays missing until the next event in `d`. This is reachable on any link where listings take more than about 250 ms, because every re-read there is late.
Fix: in explorer.rs, keep a per-flush `touched` set filled by `touch()` from note_event's Created/Removed/Renamed/unknown-Modified arms. `list` takes a late listing as final only if the folder is `announced && !touched`. The set must not depend on the order of events within one drain. With this fs_cache, the non-final re-read's notice is tied to a stream sent after the event. Further re-reads need new watcher events, so the chain stays bounded. This needs its own board row with a test (announcement + Created in one drain, loaded listings).

**(b) H2, a Fresh answer measured late: real defect, minor, uncertain; predates this diff.**
Scenario: a Fresh answer lands between `LATE_LISTING` (250 ms) and `LIST_WAIT`. The explorer marks the folder `pending`, but the cache registered no notice. The rows shown are correct. The flag stays until the next in-time re-read of that folder. Meanwhile a `Modified(d)` for the folder path itself would be taken as an announcement. The following late re-read would then be final with a listing that predates the change, so a row would be lost until the next event. Whether the helper's watcher ever reports `Modified` for a directory path decides between minor and major. I have not verified that.
Fix: decide `pending` from the answer kind instead of wall time. `RemoteFs::children` would report Fresh vs Stale to the explorer, which needs an fs.rs/explorer.rs API change and its own row.

## Files read
- `git show ef27e737` (fs_cache.rs, whole diff)
- crates/vr-remote/src/fs_cache.rs (Key, State, forget_root context)
- crates/vr-remote/src/fs.rs:1200-1260 (`children`, notice), :279, :433
- crates/vr-remote/src/watch.rs:88-92 (`broadcast`)
- crates/vr-ide/src/commands/explorer.rs: 272-345, 405-440, 610-680, 740-770, 860-890, 1916-1990, 2000-2100
- $TEAM_WS/04_dev_LT-LIST.md, decisions.md (LT-ROOT/LT-LIST lines), 04_dev_LT-ROOT.md:180, review_LT-ROOT.md

## Rule check LT-LIST
| Rule | Result | Evidence |
|---|---|---|
| LOST-UPDATE | pass | fs_cache.rs:178-186: an ask made during a stream gets a queued fetch that starts after the ask. :220-226 and :267: the notice runs only when the fetch the latest late ask waits on ends, after `remember` in the same lock section. Tests `…never_takes_a_stream_sent_before_it` and `…announced_with_a_listing_read_after_the_latest_late_ask` turn red under M1/M2 (red-M1.log, red-M2.log). |
| LIFE / concurrency | pass (1 minor) | consistent lock order; one running and one queued fetch per key; every fetch gets a result (thread loop, or Busy on spawn failure); waits stay bounded by `wait`; caps unchanged. Minor: spawn-failure notice window at :288-300. |
| Oracles not loosened | pass | `git show --stat`: fs_cache.rs only; existing fs_cache tests untouched; no remote_explorer test or 2 s bound changed. |
| BASE-32 (LT-ROOT ruling) | pass | late asks still answer Stale(last) or Pending (:227-230). With the `late_answers` arm, a root check's late re-read still gets exactly one announcement, now from the queued fetch. The `announced > 0 && reads == 1` oracle is unchanged and passes 29/29 ×3 and 12/12 under load (notes). |
| USER-13 | pass | queueing, notice deferral and Busy decided in code |
| USER-21 | pass | test data `a.txt` and `saved.txt`, comments generic; no other project, host or account named |

APPROVED

## Quick pass re-check (b099c364, fs_cache.rs spawn-failure branch, +16/-5)

**The minor finding at :288-300 is fixed.** One state-lock section now removes the slot and stores `Err(Busy)` in the first fetch and in the queued fetch. The lock order is state → `result`, the same as the fetch thread. `notify_all` and the notice run after the lock is released. A waiter still re-checks `fetch.result` under the state lock before it registers a notice (:215-219, unchanged), so it either finds Busy or finds the slot. The window is closed.

**Nothing new opened.**
- The queued `Run` and its `Session` clone are now dropped inside the state lock. That clone cannot be the last handle of its session: the same key means the same generation, and the caller of `spawn` still holds its own clone of that `Session` (sharing the same `Arc<Guard>`), so `Guard::drop` → `Shared::end` cannot run under the cache lock.
- `end`'s watchers (remote.rs `set_state`, pty.rs) do not touch the cache in any case.
- No new allocation path or lock nesting.

**No test: acceptable.**
- Thread start failure cannot be produced without a test-only hook in production code, which would cost more than the 10-line branch it covers.
- The branch only stores the same result the fetch thread stores, under the same lock order. It is checked by reading, as the previous version was.
- The finding it closes was not reachable at `LIST_WAIT`.

| Rule | Result | Evidence |
|---|---|---|
| LIFE / concurrency | pass | b099c364: results stored in the slot-removal section; no ask can miss both its result and its slot |
| Oracles not loosened | pass | only the spawn-failure branch changed; no test touched |

APPROVED
