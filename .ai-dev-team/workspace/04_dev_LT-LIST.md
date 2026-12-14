# LT-LIST Remote folder listings: an ask never takes the answer of a stream sent before it
- Worktree: .worktrees/lt-list, branch team/lt-list at 16ee2505.
- Experiment copies (BASE-51): `qa-artifacts/LT-LIST/{fs_cache.rs,explorer.rs,remote_explorer_tests.rs}` (HEAD 16ee2505); `fs_cache.rs.fixed` = the tested fix.
- Files changed: crates/vr-remote/src/fs_cache.rs only (explorer.rs and remote_explorer_tests.rs carried measurement lines only; restored with cp, `cmp` identical to HEAD; `git diff --stat` shows fs_cache.rs alone).
- Tests added (fs_cache.rs): `fs_cache_a_re_read_after_a_write_never_takes_a_stream_sent_before_it`, `fs_cache_a_late_answer_is_announced_with_a_listing_read_after_the_latest_late_ask` (held fake `Folder` through the new `Source` trait).
- Commands run + result: see `## Commands` at the end.
- Deviations from the plan: (1) one fix, not two: measurement shows the change test's miss is the same join (lost update), not UI-thread waits; no change for "answer an announced re-read from the cache" (it would lose a watcher change merged into the same flush) nor for parallel fetches (needs fs.rs + explorer.rs `flush_dirty`); see Self-review. (2) note_written_at unchanged (the cache fix covers it).
- Out-of-scope issues noticed: (a) explorer.rs `list` takes a late announced re-read as final (`late && !announced`): if a watcher event for a change made after the announced stream read the folder is drained in the same flush, that final listing lacks it and the re-read's own announcement hits the known-path arm of `note_event` (lost until the next event). Only on a loaded machine (the re-read must be late). Fix belongs in explorer.rs (keep the folder pending when the re-read was dirtied by a watcher event too). (b) H2 rest (LT-ROOT notes): a Fresh answer measured late (250-300 ms) leaves a folder pending with no announcement; unchanged here.

## Progress
- 09:00 read brief, LT-ROOT notes (proposed split, 02:30 line), fs_cache.rs, RemoteFs::children (fs.rs, read only), explorer.rs list / reload / note_event / flush / note_written_at, remote_explorer tests.
- 09:01 measurement build (build-measure.log; temporary `LTL` eprintln lines in fs_cache.rs list/fetch thread, explorer.rs list/note_event, the change test's write) → qa-artifacts/LT-LIST/bin-measure. measure.sh: BURN busy loops + K loops of the remote_explorer set, meanwhile N runs of change_on_the_server_shows_within_two_seconds with --nocapture.
  - m1 (8 busy, 2 set loops): 10/10 ok, every listing in time (<= 16 ms), no late listing.
  - m2 (24 busy, 4 set loops, load avg 20): 12/12 ok, listings <= 64 ms.
  - m3 (32 busy, 6 set loops, load avg 74): 25/25 ok, longest listing 225 ms, 0 `late=true`; write -> watcher event 211-284 ms (helper debounce 200 ms), write -> both rows shown worst 428 ms.
  - Reading: the H5 chain (late listing, then an announced re-read that waits LIST_WAIT again) never happened even at load avg 74; the UI-thread waits are not what makes the test miss 2 s. The LT-ROOT failure line (greena/run2: `lib.rs` (src) in, `new.txt` (root) missing at 2.028 s, i.e. at wait_for's 2 s deadline) is what the join gives: a root fetch still in flight from the show/expand (an announced re-read late on a loaded machine leaves its fetch running with a notice), the `Created(new.txt)` re-read joins it, takes its in-time answer read before the write as final, and that fetch's announcement then hits the "known path" arm. Same cause as the suspected written_server_file loss (LISTJOIN). So one fix: an ask never takes the answer of a stream sent before it.
- 09:05 fix in fs_cache.rs (measurement lines gone; explorer.rs and remote_explorer_tests.rs restored from the HEAD copies, `cmp` identical): per folder one stream runs; asks that come while it runs share the next fetch, started when it ends (never its answer); the notice is kept per folder with the order of the fetch the latest late ask waits for, so an earlier stream ending does not announce; `Source` trait (Session = the helper; a held fake in the unit tests). fs.rs call site unchanged (`list(&session, ..)` with S = Session).
- 09:06 green: `cargo test -p vr-remote --lib fs_cache` 5 passed (green-fs_cache.log). Fixed copy: qa-artifacts/LT-LIST/fs_cache.rs.fixed. Red proof M1 (queued asks take the answer of the stream sent before them = the join) running.
- 09:06 red proofs (fixed copy taken first; each mutation undone with `cp fs_cache.rs.fixed`, `cmp` identical):
  - M1 (red-M1.log; the fetch thread hands a queued fetch the answer of the stream before it instead of sending a new one = the old join): `3 passed; 2 failed` — a_re_read_after_a_write… :543 left ["a.txt"] right ["a.txt","saved.txt"]; a_late_answer_is_announced… :582 left [["a.txt"]] right [["a.txt","saved.txt"]].
  - M2 (red-M2.log; an ending stream runs the notice whatever fetch it waits for): `4 passed; 1 failed` — a_late_answer_is_announced… :582 left [["a.txt"]] (the announcement came with the listing read before the write).
- 09:07 rustfmt --edition 2024 on fs_cache.rs only (one test line wrapped); `--check` clean; fixed copy refreshed.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| a held server listing in unit tests | fs_cache.rs tests, testkit.rs (`cut`/`heal` hold both directions, so a stream cannot read the folder before a write and answer after it) | new `Source` trait (Session = helper) + a held fake `Folder` in fs_cache tests |
| one stream per folder, late-answer notice | fs_cache.rs `Cache::list` / `spawn` | kept: same thread name, caps, `remember` / `recall`, LRU, `forget_root`; the per-fetch notice became a per-folder notice with the order it waits for |
| load harness | qa-artifacts/LT-ROOT/load.sh, par.sh | copied to qa-artifacts/LT-LIST; measure.sh added (single test with --nocapture beside set loops) |

## Failure cases
- concurrency lost update (brief): an ask after a write that joins a stream sent before the write → test fs_cache.rs::fs_cache_a_re_read_after_a_write_never_takes_a_stream_sent_before_it (in-time path: Fresh must hold the written name; red under M1).
- lost update on the late path (an earlier stream's end announces, the announced re-read takes its listing read before the write as final) → test fs_cache.rs::fs_cache_a_late_answer_is_announced_with_a_listing_read_after_the_latest_late_ask (red under M1 and M2).
- unbounded streams per folder (one per ask) → both tests assert at most one stream at a time and that the asks behind a stream share one (`sent == 2`).
- UI-thread wait (brief): no ask waits longer than its `wait` (unchanged loop); a queued ask that does not get its answer in time returns Stale/Pending at once → both tests ask with a zero wait while a stream is held and get `Pending` at once; existing remote_explorer_shows_reading_until_the_listing_arrives and remote_explorer_empty_root_check_never_waits_on_a_hung_link (< 2 s on a cut link).
- oracle loosening (brief): no test oracle changed; change_on_the_server_shows_within_two_seconds keeps its 2 s bound; no remote_explorer test edited.
- endless re-read chain: the notice still runs once per late ask chain (one per folder, superseded, never duplicated) → test …a_late_answer_is_announced… asserts exactly one announcement; existing remote_explorer_rereads_a_late_listing_once_per_announcement.
- thread spawn failure: every ask waiting on the folder (first and queued) gets `Busy` at once and the slot is dropped → n-a for a test (a thread spawn cannot be made to fail in a unit test); code path read in self-review.
- a call that never returns (hung link): the running stream keeps its 30 s LIST_DEADLINE; asks queue behind it and each waits at most LIST_WAIT (as with the join); a reconnect is a new generation, a new key, so no queue waits behind a dead session → existing remote_explorer_shows_reading_until_the_listing_arrives.
- size limits / ownership / auth: n-a (no new input; `fetch` caps unchanged).
- crash halfway / temp files: n-a (no file written).

## Self-review
- Lock order is state → `fetch.result` everywhere (`list` after its wait, the fetch thread when it stores a result); the wait loop holds only `fetch.result`; notices run outside both locks. No deadlock path.
- The notice race: an ask registers its notice under the state lock after re-checking the result there; the fetch thread stores the result and takes the notice in one state-lock section, so a notice is either taken by that thread or the ask sees the result and returns Fresh.
- A notice waits for the fetch the latest late ask is on (`need` = max); a fetch whose order is below it leaves the notice for the queued one; with nothing queued it runs rather than being dropped (cannot happen for a newer `need`, kept as a guard).
- One stream per folder at a time and at most one queued fetch per folder (asks behind a stream share it): server load per folder is bounded as before; a queued fetch carries the session of the ask that queued it (same key, same generation).
- Spawn failure: the first and the queued fetch get `Busy` at once; a registered notice runs so its folder is asked again.
- A late ask's answer is still the last listing (Stale) or Pending, so the explorer's late/announced handling is unchanged; `LIST_WAIT`, `fetch`, the caps and `forget_root` are unchanged; fs.rs compiles unchanged (`list(&session, ..)` with `S = Session`).
- note_written_at (explorer.rs): no change needed. Its re-read now gets either a listing read after the write (Fresh) or, late, the last listing with the folder kept pending until the announcement of a stream sent after the write; that announced re-read clears `filtered` for the folder (`reload`), so the row appears.
- LISTWAIT (H5) gets no separate change: measured at load avg 20 and 74, no listing was late, no UI-thread wait chain happened, and write -> rows took at most 428 ms; the failing line LT-ROOT recorded (src row in, root row missing at the 2 s deadline) is the join's lost update this fix removes. Starting every dirty folder's fetch before waiting, or answering an announced re-read from the cache, would need explorer.rs (`flush_dirty`, `list`) and fs.rs (`RemoteFs::children` has no way to say "announced"), and answering from the cache would drop a watcher change merged into the same flush (see out of scope) — not done.

## Progress (continued)
- 09:08 self-review: a spawn failure now also runs a registered notice (fs_cache.rs `spawn`); rustfmt --check clean; fixed copy refreshed. An evidence run started before that edit was stopped (TaskStop) and run again from the start on the final code.
- 09:09 final evidence on the final code (below); binary copies removed from qa-artifacts/LT-LIST; `ps` shows no test binary or busy loop of this task.

## Commands (worktree .worktrees/lt-list, its own target, CARGO_PROFILE_DEV_DEBUG=0, cargo through run-heavy.sh)
```
# related, x3: run-heavy.sh cargo test -p vr-ide --lib remote_explorer   (cargo-re{1,2,3}.log)
re1 exit 0 test result: ok. 29 passed; 0 failed; 0 ignored; 0 measured; 1844 filtered out; finished in 2.71s
re2 exit 0 test result: ok. 29 passed; 0 failed; ...; finished in 2.70s
re3 exit 0 test result: ok. 29 passed; 0 failed; ...; finished in 2.72s
# 2 copies at once (the same test binary, re-par{1,2}.log)
test result: ok. 29 passed; 0 failed; ... finished in 1.94s   (x2)
# run-heavy.sh cargo test -p vr-remote --lib fs_cache   (cargo-fs_cache.log)
fs_cache exit 0 test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 99 filtered out
# run-heavy.sh cargo clippy -p vr-remote -p vr-ide --all-targets -- -D warnings   (clippy.log)
clippy exit 0   Finished `dev` profile
# run-heavy.sh cargo fmt --all --check   (fmt.log)
fmt exit 0
# under load: par.sh lf 4 24 <bin> remote_explorer --test-threads 8 (3 parallel loops x 4 runs, 24 busy loops; lf{a,b,c}.txt)
12/12 runs: test result: ok. 29 passed; 0 failed   (load avg 18 at the end)
# red proofs (mutations undone, cmp identical): red-M1.log 3 passed; 2 failed; red-M2.log 4 passed; 1 failed (lines above)
```

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only fs_cache.rs changed; explorer.rs (note_written_at) needed no change; fs.rs, error.rs, explorer_tests.rs untouched |
| BASE-3 | pass | both new tests red for the right reason under M1 (:543, :582), the late-path test under M2 (:582) |
| BASE-6 | pass | comments say what the code does (guard caught one "no longer" wording, rewritten) |
| BASE-14 | pass | builds, test and load runs as background tasks; no polling loops |
| BASE-15 | pass | stopped only my own tasks with TaskStop; busy loops `timeout`-bounded and killed by pid in the scripts |
| BASE-16 | pass | Reuse table: load.sh / par.sh reused, `remember` / `recall` / `fetch` kept |
| BASE-19 | pass | notes from the start, progress per step |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | `cargo fmt --all --check` exit 0; `cargo clippy -p vr-remote -p vr-ide --all-targets -- -D warnings` exit 0 (brief's guard form) |
| BASE-38 | pass | rustfmt only on fs_cache.rs |
| BASE-51 | pass | HEAD copies before measurement lines and mutations; restored with cp, cmp identical (explorer.rs, remote_explorer_tests.rs = HEAD; fs_cache.rs = fs_cache.rs.fixed) |
| BASE-54 | pass | logs and scripts only in qa-artifacts/LT-LIST; build in the worktree's own target; binary copies removed |
| COST-5 | pass | nothing left running (`ps`: no test binary, no busy loop) |
| COST-8 | pass | batched reads; edits with the Edit tool |
| COST-26 | pass | related sets only: remote_explorer (vr-ide) and fs_cache (vr-remote) |
| COST-31 | pass | Failure cases each with a test or n-a, incl. the brief's lost update, UI-thread wait, oracle loosening |
n-a: USER-22 (nothing removed); USER-21 pass (test data `a.txt`, `saved.txt`, generic comments); USER-13 pass (queueing and announcing decided in code); USER-20 pass (cargo through run-heavy).

# Fix round 1 (worktree HEAD ef27e737)
Finding (review_LT-LIST.md) [minor] fs_cache.rs:288-300: on a thread-start failure the `Busy` results were stored after the state lock was released; an ask whose wait ends in that gap finds no result and no slot, so its notice is never registered (folder pending, no announcement). -> fixed: the slot is dropped and every result (first + queued) stored in one state-lock section, as the fetch thread does; `notify_all` and the notice run after the lock is released.
- Copy before the change (BASE-51): qa-artifacts/LT-LIST/r1/fs_cache.rs (= ef27e737).
- Test: none. The gap needs `thread::Builder::spawn` to fail, which a unit test cannot cause without a test-only seam in the spawn path, and even then the gap is two statements wide with no point to hold a thread at; the fix makes the gap not exist (one critical section), checked by reading the lock order: `list` re-checks the result under the state lock before registering, so it now always sees `Busy` there.
- New states (round 1): none (same results and notice, one lock section).
- Commands (round 1, run-heavy, worktree target): rustfmt --check fs_cache.rs ok; `cargo test -p vr-remote --lib fs_cache` exit 0, 5 passed; `cargo test -p vr-ide --lib remote_explorer` exit 0, 29 passed; `cargo clippy -p vr-remote --all-targets -- -D warnings` exit 0; `cargo fmt -p vr-remote --check` exit 0 (logs qa-artifacts/LT-LIST/r1/). Diff vs ef27e737: fs_cache.rs +16/-5. Nothing left running.
- Rule compliance rows touched: BASE-3 n-a for this round (no deterministic test possible, reason above); BASE-51 pass (r1 copy); BASE-25 pass (fmt/clippy on vr-remote).

DONE LT-LIST
