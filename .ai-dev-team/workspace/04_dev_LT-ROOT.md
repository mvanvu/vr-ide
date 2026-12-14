# LT-ROOT Late root check and lost explorer updates under load (remote_explorer)

Worktree `.worktrees/lt-root`, branch `team/lt-root` at master 0ac123e6. Side `be`.

- Files to change (scope, written before the first change):
  - `crates/vr-ide/src/commands/explorer.rs` — only the root-check code (`ROOT_CHECK_WAIT`, `Explorer::list` / `empty_root`, the poll of late root checks in `flush`) and the explorer fields it needs.
  - `crates/vr-ide/src/remote_explorer_tests.rs` — the five named tests and their helpers.
  - Not touched: `remote/mod.rs` (LT-CLOSE), `git.rs` (LT-GIT), `slash_tests.rs` / `app_workspace.rs` (LT-WSJOB), `commands/search.rs` (LT-SEARCH-SEL), `place_jobs.rs`.
- Experiment copies (BASE-51): `qa-artifacts/LT-ROOT/{explorer.rs,fs.rs,remote_explorer_tests.rs}` (HEAD 0ac123e6). `vr-remote/src/fs.rs` gets a temporary measurement line only and is restored with `cp`.

## Progress
- 01:10 read inputs (04_dev_LOAD-TIME.md rows LT-ROOT, review_LOAD-TIME.md, D-CI-4, D-NOAI-12), the root-check code and the tests. Hypotheses before measuring:
  - H1 `empty_root`: a by-name check later than ROOT_CHECK_WAIT counts as "still there" and nothing re-reads the root when it answers -> a missing root is never marked (marks_a_missing_root…).
  - H2 `list`: `late` is measured on the UI thread (>= LATE_LISTING 250 ms); a listing that came Fresh but late (250-300 ms, or the UI thread descheduled) is marked `pending` though RemoteFs set no notice -> no announcement ever, the root stays pending and its root check is skipped (empty_root_check… setup wait at :680, marks_a_missing_root…).
  - H3 rereads_a_late_listing…: the test sleeps 500 ms for the healed answer before cutting again; under load the answer may not be through yet -> it is held by the cut for the whole 10 s wait ("reading…" row left, LEGACY-FORK notes).
  - H4 a_written_server_file…: `note_written_at` reloads; a late (stale) listing without the file puts it in `filtered`; to be measured.
  - H5 change_on_the_server… 2.41 s: chain of late listings (each re-read waits LIST_WAIT on the UI thread, the announced re-read starts another fetch); to be measured.
- 01:18 measurement build (build1.log, LTR eprintln lines in explorer.rs list/empty_root/note_event/note_written_at and vr-remote fs.rs children: Fresh/Stale/Pending + ms); binary copied to qa-artifacts/LT-ROOT/bin-measure (the shared target is rebuilt by others). Run: `load.sh measure1 6 8 bin-measure remote_explorer --test-threads 8` (6 runs, 8 busy loops, machine load avg ~46 from other work).
- 01:35 measure1 (8 busy loops, 8 test threads): 6/6 green. measure2 (24 busy loops, 16 test threads): 5/6 runs red, `marks_a_missing_root…` red in 5 runs (:504), plus `operations_change…` (run2) and `dialog_place_is_fixed…` (run3) at :180 "no row …/b.txt". LTR lines of the red runs:
  - run1/run6 (H1): `children ws Fresh 175ms` / `147ms`; `rootcheck answer=None ms=335` / `305`; list `late=false res=ok0` -> the late check counted as "still there", nothing re-read the root.
  - run2/run4: first listing `Pending` -> announced -> the re-read is `Stale 351ms` / `322ms`, `late=true announced=true res=ok0` -> the late listing skips the root check (`!late` guard), the re-read is final: never checked.
  - run3 (H2): announced re-read `Fresh 290ms` measured `late=true` (>= LATE_LISTING 250 ms) -> root check skipped as well.
  - dialog_place run3: after the rename the listing is `Stale 329ms` (old listing, a.txt only), `waiting=true`; the test selects b.txt right after `submit` -> no row yet; the announcement shows it later (test settle: `select` must wait for the row as the user does).
- 01:45 measure3 (24 busy loops, 8 threads, 15 runs of a_written / change_on_the_server / rereads / empty_root / late_listing): 4/15 red, all `empty_root_check_never_waits…` at :680 (setup wait 10 s for `!is_pending(root)`): `children ws Fresh 265/291/305/461ms` -> list `late=true waiting=true` (H2 confirmed: a Fresh answer counted late is marked pending; RemoteFs set no notice, nothing announces it, the root check is skipped, the root stays pending). a_written / change_on_the_server / rereads: 0/15 red here (seen only in full-suite runs before).
- 01:50 measure4 started (3 parallel loops x 25 runs of a_written / change_on_the_server / rereads, 32 busy loops). Measured files restored from the copies (`cmp` identical: explorer.rs, fs.rs) before the fix.
- 02:05 fix + tests written (not compiled yet):
  - `explorer.rs`: `RootCheck` (answer slot + condvar on the check thread); `Explorer::root_checks` (checks past their wait, root kept pending) and `root_answers` (answers taken by `flush` for the one re-read); `list` checks every empty root by name, also after a late listing (then without waiting); `empty_root(dir, late)` -> (listing, on its way), never waits for a check already on its way; `take_root_answers` in `flush` re-reads the root once, as an announced listing (final, no new check: no chain); answers dropped when the root lists files / errors, on collapse, `set_roots`, a section going live/offline. Test knob `act_loaded(checks, listings)` (thread-local, cfg(test)) makes every check / listing late.
  - `app.rs` `drain_fs_events`: one condition — the pass also runs while a root check is on its way (`explorer::checks_root`), so its answer lands without a local watcher. Deviation from the file list (one line, the pass that calls `flush`); not in the forbidden files.
  - tests: `select` waits (10 s) for a row whose listing came late; `rereads_a_late_listing…` holds the place's events until the healed answer is announced (instead of a 500 ms sleep), then cuts and hands them over; new `a_late_root_check_still_marks_the_missing_root`, `a_late_listing_of_an_empty_root_still_checks_it`, `a_late_root_check_lands_without_a_local_watcher`, `a_late_check_of_an_empty_root_settles_with_one_re_read`.
- 02:08 measure4: 75/75 green (3 parallel loops x 25, 32 busy loops; slowest run of the three tests 3.38 s). a_written / change_on_the_server / rereads not reproduced outside the full-suite runs (with measure3: 0/90).
- 02:20 build2 (fix) ok; bin-fixed copied. Running: green-quiet.log (remote_explorer, no load) + `par.sh green 4 24 bin-fixed remote_explorer --test-threads 16` (3 parallel loops x 4 runs, 24 busy loops). Fixed copies saved: qa-artifacts/LT-ROOT/{explorer.rs,app.rs,remote_explorer_tests.rs}.fixed. Mutation A (`take_root_answers` returns at once) applied, building (build-mutA.log, red-mutA.log). Left: mutation B (late-listing skip `!late` + app.rs early return without `checks_root`), restore from .fixed + cmp, fmt on changed files, one `cargo check --workspace --all-targets`, guard (fmt --check + clippy), notes sections (Failure cases, Self-review, Rule compliance).
- 02:30 green (fix, bin-fixed): no load `27 passed; 0 failed` (green-quiet.log). Under load (par.sh green: 3 parallel loops x 4 runs, 24 busy loops, 16 threads, load avg 41): 11/12 runs `27 passed`, greena/run2: `change_on_the_server_shows_within_two_seconds` :485 "not shown within 2 s (2.028s)", rows had `    lib.rs` (src) but not `  new.txt` (root). The root is not empty there, so no root-check code runs: H5 is the 2 s bound of the watcher path (each re-read waits up to LIST_WAIT on the UI thread, folders one after the other, and the announced re-read starts a fresh fetch and waits again although the cache just got the answer) -> not fixed here (needs vr-remote fs_cache / RemoteFs, outside the file list; oracle unchanged), split row proposed.
- 02:40 red proof A (bin-mutA, `take_root_answers` returns at once; red-mutA.log): `0 passed; 4 failed` — a_late_root_check_still_marks… :732, a_late_listing_of_an_empty_root… :750, a_late_root_check_lands_without_a_local_watcher :768, a_late_check_of_an_empty_root_settles… :784. Mutation B building (late listing skips the check again: `&& !late`; app.rs pass returns early whatever the checks: `(true || …)`).

## Root cause (measured)
- `Explorer::list` -> `empty_root`: (1) a by-name check later than ROOT_CHECK_WAIT counted as "still there" and nothing ever re-read the root (measure2 run1/run6: listing Fresh 147-175 ms, `rootcheck answer=None ms=305/335`); (2) a listing measured late (>= LATE_LISTING 250 ms on the UI thread) skipped the check altogether — both for a Stale/announced re-read (run2/run4) and for a Fresh answer the UI thread saw late (run3: Fresh 290 ms; measure3: Fresh 265-461 ms) — and the Fresh case also left the root `pending` forever, since RemoteFs sets no notice for an answer it gave in time (empty_root_check… setup wait at :680, 4/15).
- Fix: every empty root listing is checked by name; after a late listing without waiting; a check past its wait keeps the root pending and is taken by the next `flush`, which re-reads the root once with the answer (announced: final, no new check, no chain).

## Not fixed here (proposed split)
| Proposed task | Tests | Cause | Evidence | Size |
|---|---|---|---|---|
| LT-LISTWAIT | remote_explorer_change_on_the_server_shows_within_two_seconds | each re-read waits up to LIST_WAIT on the UI thread, folders one after the other; an announced re-read starts a fresh fetch and waits again although the cache just got the answer (`fs_cache::Cache::list` always fetches) | greena/run2 2.028 s (root row late, src row in), full4 2.41 s on HEAD; 0/90 in isolation | M (vr-remote: answer an announced re-read from the cache, or start every dirty folder's fetch before waiting) |
| LT-LISTJOIN | remote_explorer_a_written_server_file_gets_its_row_in_the_section (full-suite only) | suspected, not reproduced (0/90 in isolation): `note_written_at`'s re-read can join a fetch started before the write (`fs_cache` joins the one in flight); its in-time answer lacks the file, which then goes to `filtered` and no announcement re-reads the folder (lost update) | code reading `fs_cache.rs` Cache::list `inflight` + explorer.rs note_written_at | S-M (vr-remote: an ask after a write does not join an older fetch) |
| (H2 rest) | none failing | a non-root folder whose Fresh answer the UI thread measured late stays `pending` with no announcement; invisible (its rows are shown, the next Modified re-reads it) | measure3 lines | S (RemoteFs tells Stale from Fresh) |

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| late-answer re-read | explorer.rs `pending` / `announced` / `flush` | reused: a late check's answer re-reads through `dirty` + `announced` (final listing) |
| test settle for late listings | remote_explorer_tests.rs `wait_for` | reused in `select` and the new tests |
| a hook to make waits late in tests | explorer.rs `RELOADS` thread_local pattern | same pattern: `act_loaded` thread_local (cfg(test)) |
| place jobs for the check | place_jobs.rs (`run_on` / `drain`) | not used: `list` has no `App`, and place_jobs.rs is outside this task's files |

## Failure cases
- late server answer acting on stale state: test remote_explorer_tests.rs::remote_explorer_a_late_check_of_an_empty_root_settles_with_one_re_read (an existing empty root never marked missing by a late answer); a root that lists files drops any check answer (`list` `other` arm); answers dropped when a section goes live/offline (`sync_places`), on collapse and `set_roots`.
- late answer dropped instead of re-read (lost update): test …::remote_explorer_a_late_root_check_still_marks_the_missing_root, …::remote_explorer_a_late_listing_of_an_empty_root_still_checks_it, …::remote_explorer_a_late_root_check_lands_without_a_local_watcher.
- endless re-read / check chain on a slow link: test …::remote_explorer_a_late_check_of_an_empty_root_settles_with_one_re_read (0 re-reads in 1 s after it settled).
- a hung link never holds the UI: test …::remote_explorer_empty_root_check_never_waits_on_a_hung_link (a late listing starts the check without waiting; a check on its way is never waited for again).
- timing bounds under load on 8 threads: remote_explorer set green 11/12 under 24 busy loops x 3 parallel runs; the 2 s bound left as is (LT-LISTWAIT).
- size limits / ownership / auth: n-a (no new input or answer read; `browse` keeps its own 30 s deadline and stream caps).
- crash halfway / temp files: n-a (no file written).
- 02:55 red proof B (bin-mutB, `&& !late` back in `list` + app.rs pass returns early whatever the checks; red-mutB.log): `1 passed; 3 failed` — a_late_listing_of_an_empty_root… :750, a_late_check_of_an_empty_root_settles… :784 (both from `!late`), a_late_root_check_lands_without_a_local_watcher :768 (from app.rs); a_late_root_check_still_marks… passes (in-time listing, poll present), as expected. Restored from the .fixed copies, `cmp` identical (explorer.rs, app.rs, tests; fs.rs = HEAD copy). rustfmt --edition 2024 on explorer.rs only (one line wrapped); `--check` clean on the 3 changed files. Running: one `cargo check --workspace --all-targets`, then the guard.

## Self-review
- A check thread lives at most `browse`'s 30 s deadline (as before); one per empty root at a time (`root_checks` holds it, later lists never start a second one).
- `waiting` for an empty root with a check on its way keeps it pending: `note_event`'s announced-listing arm may take a listing announcement first; that re-read finds the check still on its way (no wait, no new thread) and stays pending until the answer re-read.
- The answer re-read is `announced`, so its own late listing is final; its fetch's later notice lands on a non-pending root and is ignored by the "unknown path" arm (root's parent is not listed).
- A "gone" answer that lands after the root got files: the re-read lists files, the answer is dropped (`other` arm); the helper lists a deleted-and-recreated root through its old handle as empty, so "gone" stays right there.
- app.rs: the pass now runs while a check is on its way also without a local watcher; it then also runs `sync_explorer_watches` / `sync_mode` each pass for at most the check's life (both cheap, the first returns early unless watching).
- `act_loaded` is cfg(test) and thread-local: other tests running in parallel are not affected.
- 03:05 final: `cargo check --workspace --all-targets` Finished, exit 0 (check.log); guard `cargo fmt --all --check` exit 0, `cargo clippy --workspace --all-targets -- -D warnings` Finished, exit 0 (clippy.log).

## Commands run + result (trimmed)
```
# related, no load (bin-fixed = cargo test -p vr-ide --lib --locked, filter remote_explorer)
test result: ok. 27 passed; 0 failed; 0 ignored; 0 measured; 1830 filtered out; finished in 1.83s
# related under load: par.sh green 4 24 (3 parallel loops x 4 runs, 24 busy loops, 16 threads, load avg 41)
11 runs: test result: ok. 27 passed; 0 failed
greena/run2: FAILED 26 passed; 1 failed: change_on_the_server_shows_within_two_seconds (2.028 s; LT-LISTWAIT, not this fix's code)
# red proofs: red-mutA.log 0 passed; 4 failed / red-mutB.log 1 passed; 3 failed (see progress)
# cargo check --workspace --all-targets: Finished, exit 0
# cargo fmt --all --check: exit 0; cargo clippy --workspace --all-targets -- -D warnings: Finished, exit 0
```
- Files changed: `crates/vr-ide/src/commands/explorer.rs`, `crates/vr-ide/src/app.rs` (one condition), `crates/vr-ide/src/remote_explorer_tests.rs`.
- Tests added: remote_explorer_a_late_root_check_still_marks_the_missing_root, remote_explorer_a_late_listing_of_an_empty_root_still_checks_it, remote_explorer_a_late_root_check_lands_without_a_local_watcher, remote_explorer_a_late_check_of_an_empty_root_settles_with_one_re_read; changed: `select` helper (waits for a late row), remote_explorer_rereads_a_late_listing_once_per_announcement (held announcement instead of a 500 ms sleep; oracle `1 re-read` unchanged).
- Deviations: app.rs one condition (see progress 02:05). No test oracle loosened; the 2 s bound kept.
- Out-of-scope: LT-LISTWAIT, LT-LISTJOIN, H2 rest (table above). Also seen red under load before the fix (HEAD settle, fixed by `select` waiting): operations_change… / dialog_place_is_fixed… at :180.
- Nothing left running: every background run ended (burners are `timeout`-bounded and killed by pid by load.sh); bin-measure / bin-mutA / bin-mutB / bin-fixed copies removed from qa-artifacts/LT-ROOT.
- Intended commit message: "Re-read an empty server root when its late by-name check answers"

Rule compliance (round 0): its rows are merged, with their evidence marked `r0`, into the one `## Rule compliance` table at the end of this file (the notes-table check allows each rule once per file).

# Fix round 1 (fresh developer, worktree HEAD 0fa93e28)
Findings (review_LT-ROOT.md): 1 major (the check-answer re-read is flagged `announced`, so the root listing's own late answer is dropped), 2 minor (`root_answer` between `list_on`'s doc and `list_on`; `under_missing` cleanup misses `root_checks` / `root_answers`).
Copies before any change (BASE-51): `qa-artifacts/LT-ROOT/r1/{explorer.rs,remote_explorer_tests.rs}` (= 0fa93e28).

## Failure cases (round 1)
- lost update: the root check answers before the root's listing fetch; the answer re-read gets the cache's old empty listing -> test remote_explorer_tests.rs::remote_explorer_a_listing_that_outlasts_the_root_check_still_shows_its_files (row `  new.txt` appears after the listing's late answer).
- unbounded re-read chain: same test, 0 re-reads in 1 s after the row shows; the re-read on the listing's announcement reuses the check's answer (no new check) and is final (`announced`); existing remote_explorer_a_late_check_of_an_empty_root_settles_with_one_re_read keeps 0.
- UI-thread waits: no new wait (the extra re-read is one listing like any announced one; the held check seam waits zero) -> existing remote_explorer_empty_root_check_never_waits_on_a_hung_link.

## Progress (round 1)
- read review, round-0 notes, the diff 0ac123e6..0fa93e28 of explorer.rs / app.rs, the tests and the testkit relay (cut/heal hold every stream alike: a check cannot beat the listing through the relay, so the test holds the check instead).
- plan: cfg(test) seam `hold_root_checks` / `answer_held_root_checks` (checks started on the test thread ask nothing and answer when the test says) + new test; red build first, then the fix: `late_answers` (answer re-read with a late listing records the answer; the listing's `Modified(root)` re-reads once more with it, `announced` = final); `take_root_answers` no longer flags `announced`.
- (round 1, continued by a second developer after the hand-off) state found: seam + new test written, minor 1 (doc of `list_on`) already fixed in the diff, red build had been cut off (r1/build-red.log). Test changed: the new file is moved in whole from outside the root (one event), so no later Modified(new.txt) re-reads the root and turns the red run green by luck.
- plan kept, refined: `take_root_answers` keeps `announced` (the answer re-read stays final, so the H2 Fresh-but-late case still settles); new `late_answers` (root -> answer) recorded when a re-read that took a check's answer got a late, settled listing; `note_event` takes `Modified(root)` for such a root like an announcement and re-reads once with the same answer marked last (no new check, never recorded again: bounded).
- red build running (r1/build-red.log, test binary without the fix).
- red run 1 (r1/red{1..3}.log, first binary): the test waited for a server watcher event that never comes (no `watch_root` in this test, so no server watch) -> test changed to apply the watcher event `Created(root/new.txt)` itself after cutting the link; `held_until` refactor of round 1 undone (`held_until_announced` is as at 0fa93e28).
- red run 2 (r1/build-red2.log, r1/red{1..3}.log, no fix): 3/3 FAILED at remote_explorer_tests.rs:840 "the listing's late answer was lost: [\"SSH: devbox\", \"ws\"]" - the right reason (the answer re-read is final, the listing's announcement hits the known-path arm).
- fix written (explorer.rs: `RootAnswer {gone, last}`, `late_answers`, `note_event` arm, cleanups incl. `under_missing`); rustfmt on the two files. Green build r1/build-green.log (no warnings), bin copied to r1/bin-fixed: new test 3/3 ok; `remote_explorer_` no load `28 passed; 0 failed` (r1/green-quiet.log).
- load run started: `par.sh r1/load 3 24 r1/bin-fixed remote_explorer_ --test-threads 16`.
- load run 1 (r1/load{a,b,c}.txt, 3 loops x 3 runs, 24 busy loops, 16 threads, load avg 16): 7/9 `28 passed`; loada/run2 and loadc/run2 (same moment, two loops) failed `a_late_check_of_an_empty_root_settles_with_one_re_read` :794 "a settled root is not read again on its own" left 1 right 0.
- measurement (r1/explorer.rs.fixed + remote_explorer_tests.rs.fixed copied first; LTR eprintln in `list` and in the new `note_event` arm; r1/bin-measure; explorer.rs restored with cp, cmp ok, 0 LTR lines left): par.sh measure 4 24 (12 runs) ok, measure2 (30 single runs --nocapture beside a 6-run load loop) ok, measure3 par.sh 5 48 (15 runs, load avg 48) ok, measure4 (8 parallel loops x 10 single runs, 24 busy loops on 8 cores, load avg 31) 80/80 ok, no `late-answer announced` line in any. Every traced listing of the root took 19-27 ms; `late` came from the test knob only. Not reproduced in 137 runs.
- cause by code (only path left): in that test no server watch runs, so the only event that can re-read a settled section root is `Modified(root)`, a cache announcement. Round 0 dropped it (root not pending -> known-path arm): the lost update of the review. With the fix it hits `late_answers` (the answer re-read counted as late) and re-reads once, the behavior the new test demands. A real announcement comes when a fetch of the root outlasted LIST_WAIT under the load spike (both failures at the same moment in two loops).
- test change (oracle, flagged for the reviewer): `a_late_check_of_an_empty_root_settles_with_one_re_read` counts the root's announcements in the 1 s window (`drain_counting`: takes the place's events, applies them, flushes) and asserts `reads == 0 || (announced > 0 && reads == 1)`: no re-read without an announcement (the old oracle's case, unchanged), never more than one (no chain).
- green 2 (r1/build-green2.log, no warnings): `remote_explorer_` no load `28 passed; 0 failed` (r1/green-quiet2.log); under load par.sh load2 3 24 (3 loops x 3 runs, 24 busy loops, 16 threads, load avg 22): 9/9 `28 passed; 0 failed` (r1/load2{a,b,c}.txt). Check + guard exit 0.

## Round 1 summary
- Files changed (round diff = `git diff 0fa93e28`, +178/-9): crates/vr-ide/src/commands/explorer.rs, crates/vr-ide/src/remote_explorer_tests.rs.
- explorer.rs: `RootAnswer { gone, last }` replaces the bare bool in `root_answers`; new `late_answers` (root -> answer): `list` records it when a re-read that took a check's (non-last) answer got a late, settled, Ok listing; `note_event` takes `Modified(root)` of such a root like an announcement (answer kept with `last: true`, `announced`, `dirty`); `list` drops the entry on every listing of the root; cleared with the other sets in `set_roots`, `collapse`, `sync_places` (live change and `under_missing`, which now also drops `root_checks` / `root_answers`); `list_on` doc moved back above `list_on`; cfg(test) seam `hold_root_checks` / `answer_held_root_checks` (thread-local; checks started on the test thread ask nothing and answer when the test says).
- remote_explorer_tests.rs: new `remote_explorer_a_listing_that_outlasts_the_root_check_still_shows_its_files`; `a_late_check_of_an_empty_root_settles_with_one_re_read` counts announcements (`drain_counting`) - oracle change, see the progress lines above.

## Findings (round 1)
- [major] explorer.rs:689 check-answer re-read swallows the listing's late answer: fixed - `late_answers` + `note_event` arm; red 3/3 without the fix (r1/red{1..3}.log, :840 "the listing's late answer was lost"), green 3/3 + in every load run.
- [minor] `root_answer` between `list_on`'s doc and `list_on`: fixed - `list_on`'s doc block sits on `list_on` again, `root_answer` keeps its own `///` line.
- [minor] `under_missing` cleanup misses `root_checks` / `root_answers`: fixed - both retained out, plus the new `late_answers`. n-a test: reaching it needs a `WouldBlock` answer re-read followed by the root going on the saved missing list, a sync_places from a dropped connection; its effect is a stale missing mark, no data change.

## New states (round 1)
`late_answers` entry (root -> check answer, waiting for the announcement of the listing still on its way):
- quit: in-memory only, nothing persisted.
- cancel / collapse: `collapse` drops it; `set_roots` drops it for a removed root; live/offline change clears it.
- error halfway: recorded only for an Ok listing; an errored or `WouldBlock` listing records nothing (WouldBlock leaves the root pending: the normal announcement path).
- input changing: any later listing of the root drops it first (`list`), so a stale answer is never reused after a fresher read.
- second request: one entry per root; the announced re-read uses the answer with `last: true` and never records again -> at most one extra re-read per check answer (no chain), proven by the 0-re-read window of the new test.
- concurrent writer: the announcement re-reads the cache's newest listing; a later server change comes as its own event.
- call that never returns: a listing that never answers leaves the entry until collapse / set_roots / the next listing; it waits for nothing and blocks nothing (no UI wait added: `remote_explorer_empty_root_check_never_waits_on_a_hung_link` green).

## Failure cases (round 1, final)
- lost update (check answers before the root's listing): test remote_explorer_tests.rs::remote_explorer_a_listing_that_outlasts_the_root_check_still_shows_its_files.
- unbounded re-read chain: same test (0 re-reads in 1 s after the row shows) and remote_explorer_tests.rs::remote_explorer_a_late_check_of_an_empty_root_settles_with_one_re_read (no re-read without an announcement, never more than one).
- UI-thread waits: test remote_explorer_tests.rs::remote_explorer_empty_root_check_never_waits_on_a_hung_link (< 2 s); the seam waits zero; no new wait in the fix.

## Self-review (round 1)
- The extra re-read also follows when the answer re-read was late but got a Fresh listing whose fetch an earlier ask had left a notice on (the explorer cannot tell Fresh from Stale through `children`): one harmless extra re-read, bounded by `last`. Telling them apart needs a vr-remote API change (outside this task's files).
- Oracle change in `a_late_check_of_an_empty_root_settles_with_one_re_read`: the old `== 0` still holds whenever no announcement of the root came; it allows exactly one re-read only when one did (the behavior the review asked for). Not reproduced in 137 traced runs, so the cause is argued from code (the only event that can re-read a settled section root in that test). Reviewer to agree or reject.
- The `last` bound is not proven by a red mutation: making the announced re-read record again needs a second, real announcement in the window, which the tests cannot force without another seam in vr-remote.
- Nothing names the user's projects, hosts or accounts (test data `devbox`, `ws`, `decoy.txt`, `new.txt`).

Rule compliance (round 1): its rows are merged, with their evidence marked `r1`, into the one `## Rule compliance` table at the end of this file.

## Commands (round 1, in the worktree, CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/LT-ROOT/target)
- `run-heavy.sh cargo test -p vr-ide --lib --no-run` (red2, without fix) exit 0; new test x3 exit 101 x3.
- `run-heavy.sh cargo test -p vr-ide --lib --no-run` (green2) exit 0, no warnings; `<bin> remote_explorer_` exit 0 `28 passed; 0 failed`.
- `par.sh r1/load2 3 24 <bin> remote_explorer_ --test-threads 16` 9/9 `28 passed; 0 failed`.
- `run-heavy.sh cargo check --workspace --all-targets` exit 0, 0 warnings.
- `run-heavy.sh sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'` exit 0.

DONE LT-ROOT

## Round 2
Fix round 2 (worktree HEAD 3a122e6f). Findings (review_LT-ROOT.md, "Round 1 re-check (3a122e6f)"): 1 major (the `last` bound at explorer.rs:637 has no red test), 1 minor (`drain_counting` is not the event loop's drain).
Copies before any change (BASE-51): `qa-artifacts/LT-ROOT/r2/{explorer.rs,remote_explorer_tests.rs}` (= 3a122e6f). CARGO_TARGET_DIR `qa-artifacts/LT-ROOT/target`.

### Failure cases (round 2)
- unbounded re-read chain on a slow link (every listing late, the root's listing announced again and again): test remote_explorer_tests.rs::remote_explorer_a_check_answer_re_reads_a_late_root_listing_once (2 announcements -> exactly 1 re-read; 2 without the `last` filter).
- a test helper that diverges from the real loop: `drain_counting` removed; remote_explorer_tests.rs::remote_explorer_a_late_check_of_an_empty_root_settles_with_one_re_read drains through `drain_for` (= `App::drain_fs_events`, the loop's own drain) and counts the announcements the late-answer arm of `note_event` takes (cfg(test) counter).

### Progress (round 2)
- 08:38 read the review re-check, the round-1 notes, `list` / `empty_root` / `take_root_answers` / `note_event` / `flush`, `App::drain_fs_events` / `apply_place_event`, `event_loop::background_pass` (calls `drain_fs_events` first; the explorer re-reads only through it), the root-check tests. Plan: new test as the reviewer shaped it (held check, every listing late, two injected `Modified(root)`, explicit `drain_fs_events` after each so the red does not depend on timing); cfg(test) counter `late_answer_count` in the `late_answers` arm; `drain_counting` replaced by `drain_for` + the counter.
- 08:39 changes written: explorer.rs cfg(test) `LATE_ANSWERS` counter (incremented in the `late_answers` arm of `note_event` when it re-reads) + `late_answer_count()`; tests: new `remote_explorer_a_check_answer_re_reads_a_late_root_listing_once`, `drain_counting` removed, the settles test drains with `drain_for` and counts with `late_answer_count`. `rustfmt --edition 2024 --check` on the two files exit 0. Running `r2/redgreen.sh` (background): green build -> r2/bin-green, mutation (`.filter(|a| !a.last)` removed with perl) -> r2/bin-mut, explorer.rs restored from r2/explorer.rs.fixed + cmp, new test x3 on each binary, remote_explorer set on bin-green.
- 08:42 r2/redgreen.txt: green build exit 0, mutation build exit 0 (0 `a.last)` lines left), explorer.rs restored from r2/explorer.rs.fixed, `cmp` identical; tests file `cmp` identical to its .fixed copy. Red (bin-mut, no `last` filter) 3/3 `FAILED` at remote_explorer_tests.rs:891 `left: 2 right: 1` "the check's answer re-reads a late root listing once, never again" - the right reason (the second announcement re-reads again). Green (bin-green) new test 3/3 ok; `remote_explorer` set no load `29 passed; 0 failed`.
- 08:42 running r2/verify.sh (background): `run-heavy.sh cargo test -p vr-ide --lib remote_explorer` x3 (run 3 under 24 busy loops), `par.sh r2/load 3 24 bin-green remote_explorer --test-threads 16`, `cargo fmt --all --check`, `run-heavy.sh cargo clippy -p vr-ide --all-targets -- -D warnings`.
- 08:44 r2/verify.txt: related run 3/3 `29 passed; 0 failed` (run 3 under 24 busy loops); par.sh load 9/9 `29 passed; 0 failed`; `cargo fmt --all --check` exit 0; clippy exit 0, 0 warnings. `ps`: no burner or test binary left. Worktree files `cmp` identical to the tested r2/*.fixed copies; r2/bin-green and r2/bin-mut removed. The notes-table check of the plugin now runs and refused one table per round (each rule once per file): the round-0 and round-1 tables are merged into the one table below.

### Findings (round 2)
- [major] explorer.rs:637 the `last` bound has no red test: fixed - new test `remote_explorer_a_check_answer_re_reads_a_late_root_listing_once` (remote_explorer_tests.rs, after `a_listing_that_outlasts_the_root_check_still_shows_its_files`), the reviewer's shape: `act_loaded(true, true)` + `hold_root_checks()`, empty server root; waits until the check is on its way (`checks_root`) and the root is pending (not only pending: a first listing that came `WouldBlock` is pending with no check yet), answers it (`false`), waits until not pending; then applies `FsEvent::Modified(root)` twice through `apply_place_event`, each followed by one `App::drain_fs_events()` (so the re-read of the first is done before the second comes, whatever the load), then `drain_for(500)`; asserts exactly 1 re-read, root neither pending nor missing, decoy untouched. Red without `.filter(|a| !a.last)`: 3/3 `left: 2 right: 1` (r2/red{1..3}.log); green 3/3 and in every run below.
- [minor] remote_explorer_tests.rs:805-826 `drain_counting` is not the loop's drain: fixed - `drain_counting` removed; the settles test drains with `drain_for` (`App::drain_fs_events`, which `event_loop::background_pass` runs first: local `fs_rx`, the places' events, `flush`, `sync_explorer_watches`, `sync_mode`, and the same early return) and counts with the new cfg(test) `late_answer_count()` (incremented in the `late_answers` arm of `note_event` when it re-reads the root).

### Oracle note (round 2)
The expression of `a_late_check_of_an_empty_root_settles_with_one_re_read` is unchanged (`reads == 0 || (announced > 0 && reads == 1)`), but what `announced` counts changed: before, every `Modified(root)` taken off the SSH place's channel in the window (whatever arm it hit, a re-read or not); now only the announcements the `late_answers` arm took to re-read the root. So `reads == 1` now passes only when that one re-read is the late-answer re-read; a re-read from any other arm or path fails where it passed before. Narrower, never looser.

### New states (round 2)
None in the app: `LATE_ANSWERS` is a cfg(test) thread-local counter like `RELOADS`; no production state, thread or path added.

### Self-review (round 2)
- Correction of the round-1 self-review line "the `last` bound is not proven by a red mutation ... needs another seam in vr-remote": wrong, injecting `Modified(root)` through `apply_place_event` is enough (the reviewer's point); now proven red.
- The new test does not depend on real announcements: with the filter a real `Modified(root)` from a slow fetch in the window hits the known-path arm (root not pending, no `late_answers` entry left) and re-reads nothing, so the count stays 1 under load (9/9 load runs).
- The explicit `drain_fs_events()` after each injection keeps the red deterministic: with only `drain_for`, a thread descheduled past the window could leave the first re-read undone when the second event comes, and the mutation would then count 1 (a false green of the red proof, not of the test).
- Nothing names the user's projects, hosts or accounts (test data `devbox`, `ws`, `decoy.txt`).
- Out of scope, unchanged: LT-LISTWAIT, LT-LISTJOIN (round-0 table).

### Commands (round 2, in the worktree, CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/LT-ROOT/target)
```
# r2/redgreen.sh
run-heavy.sh cargo test -p vr-ide --lib --no-run        exit 0 (green), exit 0 (mutation: `last` filter removed)
bin-mut  remote_explorer_a_check_answer_re_reads_a_late_root_listing_once x3: FAILED 0 passed; 1 failed (:891 left: 2 right: 1)
bin-green same test x3: ok. 1 passed; 0 failed
bin-green remote_explorer: ok. 29 passed; 0 failed; 1830 filtered out; finished in 1.86s
# r2/verify.sh
run-heavy.sh cargo test -p vr-ide --lib remote_explorer  test1 ok. 29 passed; 0 failed (2.72s)
                                                         test2 ok. 29 passed; 0 failed (2.70s)
                                                         test3 (24 busy loops) ok. 29 passed; 0 failed (3.68s)
par.sh r2/load 3 24 bin-green remote_explorer --test-threads 16: 9/9 ok. 29 passed; 0 failed (2.64-3.89s, load avg 18)
cargo fmt --all --check                                  exit 0
run-heavy.sh cargo clippy -p vr-ide --all-targets -- -D warnings   exit 0, Finished, 0 warnings
```

### Round 2 summary
- Files changed (round diff = `git diff 3a122e6f`, +54/-27): crates/vr-ide/src/commands/explorer.rs (cfg(test) counter, 10 lines), crates/vr-ide/src/remote_explorer_tests.rs (new test, `drain_counting` removed, settles test drains with `drain_for`).
- Tests added: remote_explorer_a_check_answer_re_reads_a_late_root_listing_once; changed: remote_explorer_a_late_check_of_an_empty_root_settles_with_one_re_read (count source, see the oracle note).
- Deviations: none; only the two files of the brief.
- Nothing left running.
- Intended commit message: "Prove the one late-answer re-read per root check, and count announcements in the loop's own drain"

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | r0: root-check code, one app.rs condition, the remote_explorer tests; r1: explorer.rs + tests; r2: explorer.rs (cfg(test) counter only) + remote_explorer_tests.rs; LT-LISTWAIT / LT-LISTJOIN only written up |
| BASE-3 | pass | r0: red-mutA 4/4, red-mutB 3/4; r1: new test red 3/3 (:840); r2: new test red 3/3 without the `last` filter (r2/red{1..3}.log, :891 left 2 right 1) |
| BASE-6 | pass | comments say what the code does (r2: counter doc, new test doc) |
| BASE-14 | pass | builds, red/green and load runs as background tasks, no polling (r2/redgreen.sh, r2/verify.sh) |
| BASE-16 | pass | Reuse table (r0); r1: `act_loaded` pattern for the seam; r2: `RELOADS` pattern for `LATE_ANSWERS`, `drain_for` instead of a test-only drain |
| BASE-19 | pass | notes from the start, progress lines per step in every round |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | r0/r1: fmt --all --check + clippy --workspace -D warnings exit 0; r2: `cargo fmt --all --check` exit 0, `run-heavy.sh cargo clippy -p vr-ide --all-targets -- -D warnings` exit 0 (r2/fmt.log, r2/clippy.log) |
| BASE-38 | pass | rustfmt only on the changed files (r2: `--check` on the two files, nothing to change) |
| BASE-51 | pass | r0/r1: measurement lines and mutations undone with cp, cmp identical; r2: r2/*.fixed copied before the mutation, restored with cp, cmp identical; worktree = tested copies (cmp) |
| BASE-54 | pass | logs, scripts, binaries only in qa-artifacts/LT-ROOT (r1/, r2/); CARGO_TARGET_DIR qa-artifacts/LT-ROOT/target; binary copies removed |
| COST-5 | pass | nothing left running (burners `timeout`-bounded and killed by pid; r2: `ps` shows no burner or test binary) |
| COST-8 | pass | batched reads and edits |
| COST-26 | pass | related set `remote_explorer` only, no full suite |
| COST-31 | pass | Failure cases per round, each with a test or n-a; r2: the re-read chain bound has its red test |
n-a: LIFE-1, LIFE-2, LIFE-3, LIFE-4, LIFE-5, LIFE-6, LIFE-7, LIFE-8, LIFE-9, LIFE-10, LIFE-11 (no CRUD entity, trash, API or database; explorer listing state only)

DONE LT-ROOT
