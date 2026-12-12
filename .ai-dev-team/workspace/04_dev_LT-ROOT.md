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

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | 3 files: the root-check code, one app.rs condition, the remote_explorer tests; LT-LISTWAIT / LT-LISTJOIN only written up |
| BASE-3 | pass | red-mutA.log 4/4 red, red-mutB.log 3/4 red for the named reasons; measure2/measure3 reds on HEAD |
| BASE-6 | pass | comments state current behaviour (guard hook passed) |
| BASE-14 | pass | builds and runs as background tasks, no polling |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | notes from the start, progress per step |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard run as written: fmt --all --check exit 0, clippy -D warnings exit 0 |
| BASE-38 | pass | rustfmt only on explorer.rs (the one file it changed) |
| BASE-51 | pass | copies in qa-artifacts/LT-ROOT; measurement lines and mutations undone with cp, cmp identical |
| BASE-54 | pass | logs, copies, scripts only in qa-artifacts/LT-ROOT; shared CARGO_TARGET_DIR |
| COST-5 | pass | nothing left running |
| COST-8 | pass | batched reads and edits |
| COST-26 | pass | related set only (remote_explorer), no full suite |
| COST-31 | pass | Failure cases section, each with a test or n-a |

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
