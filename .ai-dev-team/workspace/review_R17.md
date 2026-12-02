# Review R17 — RemoteFs, bounded cache, watch pump (code + security)

Tools used: Read, Bash (git show/diff, grep, sed), Skill. No suites run.
Scope: worktree `.claude/worktrees/r17`, commits b53dfa4 + 8ea8585.

## Files read
- crates/vr-remote/src/fs.rs — read
- crates/vr-remote/src/fs_cache.rs — read
- crates/vr-remote/src/watch.rs — read
- crates/vr-remote/src/lib.rs (+2) — read
- crates/vr-remote/tests/fs_conformance.rs — read (helpers, every fake-helper test, the changed tests)
- Followed contracts: vr-remote/src/session.rs (open, stream queue caps, push_bulk), vr-server/src/watch.rs (WatchMode handling, one stream per connection), vr-core/src/watch.rs + vr-fs/src/conformance.rs (`watch_dirs` semantics)

## Findings

[major / medium] crates/vr-remote/src/fs.rs:622-625 — CWE-770 file read has no client size cap (SEC-R29)
Data path: helper `Data` frames → `bytes.extend_from_slice` in `read()`; only the deadline (10 s + 16 s) ends the loop.
Exploit: a hostile or broken helper answers a `Read` with `Data` frames and no `ReadDone`. The session queue cap (4 MiB) does not help because this loop drains it. At link speed that is gigabytes before the deadline, and the client runs out of memory. The sha/size check only runs at `ReadDone`.
Fix: stop the read with `TooLarge`/`Proto` (dropping the stream cancels it) as soon as `bytes.len() + d.len() > MAX_FILE`. Add a fake-helper test that sends MAX_FILE+1 bytes.

[major] crates/vr-remote/src/watch.rs:456-466 — `watch_dirs`/`unwatch_dirs` send `WatchMode::Path`, which is recursive on the helper. The local contract is flat.
Scenario: locally, `Watcher::watch_dirs` adds the folders to `flat` (the folder and its children: vr-core/src/watch.rs:242-254). The helper turns `Path` on a folder into `What::Tree(walk_tree…)` (vr-server/src/watch.rs:217-219). If `watch_dirs([root])` names the root of a repo with more than 4096 folders, the helper answers `limit_error`, and nothing is watched in a case that works locally. Smaller trees report events from folders the caller never asked about. The conformance case passes only because its folders have no subfolders.
Fix: use `Mode::Dir` in both methods. Add a fake test that asserts `WatchMode::Dir` on the wire.

[major] crates/vr-remote/src/watch.rs:221-255 — when the watch stream ends, nobody is told and watching stays dead
Scenario: the client cancels the stream with `Overflow` (4 MiB of events queued while the pump is blocked in `is_own`: up to OWN_WAIT 2 s plus a Stat of up to 10 s per event on a saved path), or the helper ends it. The pump then sets `live = None` and sends no `FsEvent::Error` or `Rescan`. The next `add` reopens `Watch`, but the helper still has `streaming = true` and refuses with Busy "a watch stream is already open" (vr-server/src/watch.rs:90). That Busy arrives asynchronously, so `add` returns Ok. From then on the explorer and open files never update (AC-R6 "within 2 s"), and SEC-R29 asks for an overflow to end in a rescan, not in silence.
Fix: on an abnormal end, dispatch `FsEvent::Rescan(root)` for each root (or `Error`) to every set. Then reopen with a short backoff until the helper accepts. Do not run `stat` or the OWN_WAIT wait on the pump thread (hand the own check to a worker, or pass the event through when the record is still `Saving`). Add a fake test: Overflow/Cancelled on the watch stream → a Rescan arrives, and a later event is delivered.

[major] crates/vr-remote/tests/fs_conformance.rs:315-355 — no test proves that a lost save is re-sent with the same `save_id` (SEC-R14/R15 evidence)
Scenario: change `Some(l.save_id)` to `None` in `resend_lost_saves` (fs.rs:575). `save_whose_answer_is_lost_is_resent_with_the_same_id` still passes, because the real helper answers `Written` when the file already holds that sha. M8 only checks that the save is kept. The test name claims more than the test checks, and the developer's SEC-R14 row cites it.
Fix: add a fake-helper test. The first Write loses its answer (deadline), `resend_lost_saves` sends a second Write, and the test asserts the same `save_id`, `expect`, sha and body. Log that mutation.

[minor] crates/vr-remote/src/fs.rs:713 — lost saves pile up per path without limit (each up to 16 MiB). An older lost save of a path is not dropped after a newer save of that path succeeds, so a later `resend_lost_saves` reports `ChangedOnDisk` for a version the user has already replaced. Fix: keep one lost save per path and drop it when a newer save of the path succeeds.

[minor] crates/vr-remote/src/fs_cache.rs:76 — `last` is never evicted and is not cleared by `close_root`. It holds one listing (up to 100 000 entries) for every folder and flag set ever asked about. Fix: clear the root's keys on close and cap the map (LRU).

[minor] crates/vr-remote/src/fs.rs:494 — `open_root` stores the helper's `real` without checking it. A relative path, an empty one or one with `..` is accepted as a root path (`""` matches every path through `starts_with`). Fix: refuse a `real` that is not absolute or not normal, with `Proto`.

Out of scope (judged): `push_bulk` without a deadline (FR-6) belongs to session.rs, and R17 need not carry it. Until FR-6 lands, though, the save path's "every blocking wait has a deadline" holds only for receives. The missing `Remote::fs()` facade is the rider for R22/R23 and is fine.
Test changes for flakiness (2 s base deadline, asking again until served, the drain in the fake) still prove their ACs: the drain panics on any `End`, so "stops sending" is still asserted. Apart from the same-id gap, the mutation log is credible.

## Rule check R17
| Rule | Result | Evidence |
|---|---|---|
| AC-R6 | fail | ops: create/rename/copy/move/delete conformance over the helper pass; watch: `watch_dirs` is recursive and a watch stream that ends stays silent (findings 2, 3) |
| AC-R7 | pass | fs.rs:916-948 `to_bytes()?` refuses read-only documents; fs.rs:676 TooLarge before any data; conformance save/BOM/FIFO tests |
| AC-R8 | pass | fs.rs:796-820 (one retry, only when the bytes are the same), 932-941; tests at lines 595 and 685 |
| SEC-R12 | pass | fs.rs:630 an `outside` the client did not ask for is refused; consent is kept per path (547, 906-909); the Debug output hides the target (66-82) |
| SEC-R13 | pass | the client checks the token covers the bytes (fs.rs:636); the byte round trip test |
| SEC-R14 | fail | the code is correct (token, fresh getrandom id, sha, same id kept on resend), but no test shows the same id on resend (finding 4) |
| SEC-R29 | fail | listing caps and the event flood cap are fine (fs_cache.rs:200-215, watch.rs:266-283); a read is not capped (finding 1); an overflow ends in silence, not a rescan (finding 3) |

CHANGES_REQUESTED

## R17 re-check (fix round 1)

Scope: commit 2556796 (`git show HEAD` in the worktree, after the master merge c0f2f1a). Files read: crates/vr-remote/src/fs.rs, fs_cache.rs, watch.rs and tests/fs_conformance.rs, all read in full. Also read: 04_dev_R17.md `## Fix round 1`, qa-artifacts/R17/mutations-fr1.log, and session.rs:148-175 and 490-515 to check the developer's answer to finding 1.

### Earlier findings
| # | Status | Evidence |
|---|---|---|
| 1 read without a client cap | refuted (my error) | session.rs:158 gives `Read` the rule `DataRule::Limit(max.min(MAX_FILE))`, and session.rs:504-508 returns `OverDataLimit` (the session ends) once `data_seen > max`. Memory is capped before `read()` sees a frame. The new test `read_that_goes_past_max_file_ends_the_session_at_the_cap` proves it (mutation F1/F1b caught); accepting `Overflow` as well is justified |
| 2 `watch_dirs` recursive | fixed | watch.rs:542-553 now uses `Mode::Dir` for both; `watch_dirs_is_flat_on_the_wire` (F2) |
| 3 an ended stream goes silent | fixed | watch.rs `pump`: one Rescan per root per outage, then a reopen after a pause of 50 ms doubling to 2 s, with Busy treated as an ended stream. The thread exits when the place is dropped (Weak upgrade fails) or when a rearm replaced its generation (checked under the hub lock before each reopen). There is no busy spin: every loop sleeps at least 50 ms. Nothing grows without limit: the worker queue is a `sync_channel(4096)` fed by `try_send`, a full queue turns into a Rescan, and there is one worker per pump that ends when `tx` is dropped. The own-save check and its Stat now run on the worker, so the pump only does `try_send`. That has no dedicated test, but the code makes it plain and I accept it. Tests: `ended_watch_stream_rescans_each_root_and_reopens_past_busy` (F3, F4) |
| 4 same-id resend unproven | fixed | `lost_save_is_resent_with_the_same_id_expect_hash_and_bytes` compares the whole Write request and the body; F5 (`Some(l.save_id)` changed to `None`) caught |
| 5 lost saves pile up | fixed | fs.rs keeps one lost save per path, dropped when a newer save succeeds; the resend keep-check is now by path; `lost_saves_keep_one_per_path_and_a_newer_save_drops_it` (F6, F7) |
| 6 `last` never evicted | fixed | LRU with LAST_MAX=256; `close_id` calls `forget_root`; unit tests (F9, F10) |
| 7 `real` unchecked | fixed | `normal_absolute` (the rebuilt path must be byte-identical) and the opened id is closed again; test (F8). The wire already refuses empty and relative paths |

### New findings
[minor] crates/vr-remote/src/fs.rs:284-290 — `root_paths` was inserted between `path_of`'s doc comment and `path_of`. rustdoc now gives `root_paths` both doc blocks and leaves `path_of` with none. Fix: move `root_paths` (and its doc line) above `path_of`'s comment.

[minor / low] crates/vr-remote/src/watch.rs:256-262 — a stream that brings one event and then ends resets the pause to 50 ms and starts a new outage. A hostile helper that repeats this makes the client send about 20 `Rescan`s per second to every set (each one a re-listing). It is limited to that rate and only reachable from a hostile helper. Fix: reset `pause`/`outage` only after the stream has lived `STREAM_SETTLED`, not when it brought an event.

## Rule check R17
| Rule | Result | Evidence |
|---|---|---|
| AC-R6 | pass | flat `watch_dirs` on the wire; an ended stream gives a Rescan and is reopened; the 4 watch conformance cases over the helper are in the 50/50 fs_conformance run (fr1-final.log in the notes) |
| AC-R7 | pass | save/open path unchanged since round 0 (fs.rs:916-948, 676) |
| AC-R8 | pass | unchanged; one retry only when the bytes are the same (fs.rs save_own) |
| SEC-R12 | pass | unchanged: an `outside` the client did not ask for is refused, consent is kept per path, the target is hidden from Debug |
| SEC-R13 | pass | the token must cover the bytes (fs.rs read); the Read data cap is in the session (session.rs:158, 504-508) |
| SEC-R14 | pass | token, fresh getrandom id and sha; the resend keeps the id, the request and the body (new test, F5 caught) |
| SEC-R29 | pass | listing page/entry caps; the cache is limited to 256 listings; event cap → Rescan; the worker queue is bounded; an ended or overflowed stream → Rescan + reopen; one lost save per path; Read data capped by the session |

APPROVED
