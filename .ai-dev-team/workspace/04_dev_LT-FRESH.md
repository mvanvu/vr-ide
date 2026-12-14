# LT-FRESH Pending decided from the listing's kind (Fresh vs Stale), not elapsed time

Worktree `.worktrees/lt-fresh` (branch team/lt-fresh @e756ea2f). Tools available: Bash, Read, Edit, Write, Skill, Agent, ToolSearch (deferred: Monitor, TaskStop, SendMessage, ...), SubagentHandback.

## Progress
- step 1 (verify): probe of vr-core's watcher set up as the helper sets it up (flat `watch_dirs` on root, folder, subfolder), 17 operations: see `## Verification`.
- step 2 (red): tests written (list in `## Tests added`); fs.rs signal written (`Listed`, `take_listed`); red run on the unchanged explorer.rs: logs `qa-artifacts/LT-FRESH/red-ide.log`, `red-remote.log`.
- step 2 result: red-ide.log `FAILED. 1 passed; 5 failed` (the 5 new explorer tests, each at its oracle: "the replaced folder kept its old listing", 2x "the change in src was lost", "waiting for an announcement that never comes: src true root true", local rows without t2.rs); the reworked check-answer test passes on the old code too (setup only). red-remote.log: the fs.rs test passes (written with the signal).
- step 3 (green): explorer.rs edited per `## Next steps` 1-4 (done); first green run all ok (`green.sh` logs `green-*.log`), clippy/fmt not finished then.
- step 4 (second developer, gap found in review of step 3): a `Modified(folder)` of the folder itself that comes while the folder is pending, in a drain of its own, is taken as the announcement; its re-read is late (`Stale`, the listing from before the change) and final, and the real announcement then lands in the `owed` arm and is dropped: change lost. New test `remote_explorer_a_change_of_the_folder_itself_while_it_waits_is_never_dropped` red on the step-3 code (`red-early.log`, oracle "the re-read of an unannounced change was taken as final", :1056).
- step 4 fix: fs_cache tells it. `Answer::Stale { listing, early }`: `early` = an earlier late ask's notice was still unfired when this ask stopped waiting (`slot.notice.is_some()` before the replace); `Listed::Stale { early }` in fs.rs; explorer `fin = announced && !touched && (check_answer.is_some() || !early)` (a check's answer is no cache announcement: its late listing is re-read via `late_answers`). Backups: `orig/fs_cache.rs` (e756ea2f), `explorer.step3.rs`, `fs.step3.rs`, `fs_cache.green.rs`.
- step 4 test rework: `remote_explorer_a_check_answer_re_reads_a_late_root_listing_once` injected fake `Modified(root)` announcements while the link was cut; with `early` the cache rightly says such an event is not the announcement, so the test now delivers the real one (`heal`, `held_until_announced`, `cut` again, apply, drain: the late re-read is final; `heal`, 500 ms: exactly 1 re-read). Oracle unchanged. First green with `fin = ... && !early` alone failed this test and `..._outlasts_the_root_check_still_shows_its_files` (`g2-ide.log`): the check-answer exception is needed and covered.
- step 4 mutation (BASE-51): `early = false` in fs_cache → `fs_cache_a_late_ask_before_an_earlier_ones_announcement_is_early`, `fs_children_tells_...`, and the new explorer test fail (`mut-early.log`, `mut-early-ide.log`); restored, `cmp` clean.
- final batch: `final.sh` (explorer set, remote_explorer x2 more, 4 parallel copies + vr-remote lib as load, fs_conformance, clippy, fmt) → `f-*.log`. All ok: f-ide 98 passed, f-re2/f-re3/f-load1-4 39 passed each, f-remote 106 passed, f-fsconf 57 passed, clippy exit 0, fmt exit 0. run-heavy (2 slots) serialized the f-load copies, so `load.sh` ran 3 copies of the built test binary at once in one slot: `l-copy1-3.log` 39 passed each, loadavg 3.4 on 8 cores. Nothing left running.

## Verification

### Does the server watcher report `Modified` for a directory path? Yes (3 of 17 operations)
Probe: `qa-artifacts/LT-FRESH/probe/` (own cargo project depending on the worktree's `vr-core` by path; no project file touched). The helper's watch (`crates/vr-server/src/watch.rs`) uses `vr_core::watch::Watcher::watch_dirs` (flat, one inotify watch per folder), so the probe watches `<t>`, `<t>/d`, `<t>/d/sub` the same way, runs one operation per fresh tree and collects 900 ms of events.

```
mkdir_in_d                   dir-Modified=0 events=["Created(\"<t>/d/new\")"]
touch_sub_utime              dir-Modified=0 events=[]
chmod_sub                    dir-Modified=0 events=[]
create_file_in_sub           dir-Modified=0 events=["Created(\"<t>/d/sub/x\")"]
append_file_in_sub           dir-Modified=0 events=["Modified(\"<t>/d/sub/a.txt\")"]
remove_file_in_sub           dir-Modified=0 events=["Removed(\"<t>/d/sub/a.txt\")"]
rename_file_in_sub           dir-Modified=0 events=["Renamed(\"<t>/d/sub/a.txt\", \"<t>/d/sub/b.txt\")"]
rmdir_then_mkdir_sub         dir-Modified=0 events=["Created(\"<t>/d/sub\")"]
mv_sub_away_then_mkdir       dir-Modified=0 events=["Renamed(\"<t>/d/sub\", \"<t>/d/sub.old\")"]
rename_dir_over_empty_sub    dir-Modified=1 events=["Modified(\"<t>/d/sub\")"]
sub_out_and_other_in         dir-Modified=0 events=["Created(\"<t>/d/sub\")"]
d_renamed_then_mkdir_d       dir-Modified=0 events=["Renamed(\"<t>/d\", \"<t>/d2\")"]
root_renamed_then_mkdir      dir-Modified=1 events=["Modified(\"<t>\")"]
root_removed_then_mkdir      dir-Modified=1 events=["Modified(\"<t>\")"]
symlink_dir_replaced         dir-Modified=0 events=["Created(\"<t>/d/ln\")"]
burst_in_sub                 dir-Modified=0 events=[50 Created/Removed of files in sub]
git_like_dir_swap            dir-Modified=0 events=["Created(\"<t>/d/sub\")"]
TOTAL dir-Modified=3
```
A folder replaced by a rename over it, and a watched root removed or renamed and made again, reach the client as `Modified(<folder>)` and as nothing else. Source: notify's inotify backend turns `IN_MOVE_SELF` into `Modify(Name(From))` and vr-core's `translate` reports a touched path that still exists and was not created in the batch as `Modified`. So the defect class is **major**, as the board row says.

### Does a late Fresh answer today leave the folder pending with no notice? Yes
`crates/vr-ide/src/commands/explorer.rs` `list()` (e756ea2f): `late = started.elapsed() >= late_listing()` (250 ms) and `waiting = checking || (is_remote() && late && !fin)`. `fs_cache::list` returns `Fresh` whenever the fetch is in by the end of the wait (300 ms, and later on a loaded machine: the result is re-checked under the state lock after the wait) and registers a notice only for `Stale`/`Pending`. So a `Fresh` answer measured at ≥ 250 ms marks the folder pending and no announcement ever comes. Reproduced deterministically by `remote_explorer_a_listing_read_for_its_ask_is_not_pending_however_long_it_took` (every listing measured late through the existing `act_loaded(false, true)` hook; red log below).

### What the verified `Modified(folder)` does in the explorer today (the major part)
`note_event`: `Modified(p)` hits the announcement arm when `p` is pending, else the "known path" arm, which ignores a path its parent's listing knows. An open folder is always known, so:
1. Folder pending without a notice (above) + a real `Modified(folder)` → taken as the announcement → re-read; on a held link that re-read is late, `Stale(last)` from before the change, and final (`announced && !touched`); the cache's own notice later arrives while the folder is not pending → ignored → the change is lost until the next event in the folder (`remote_explorer_a_folder_replaced_on_the_server_is_read_again`).
2. A real `Modified(folder)` on a settled folder (remote or local) → ignored outright → the folder keeps its old listing (`explorer_rereads_an_open_folder_reported_changed_itself`).
3. A real `Modified(folder)` in the same drain as a genuine announcement (either order) → one of the two is the announcement, the other is ignored, the late re-read is final → change lost (`remote_explorer_a_late_announced_listing_never_drops_a_change_of_the_folder_itself`, `…_a_change_of_the_folder_itself_before_its_announcement_is_never_dropped`) — the brief's failure case "a lost update between an announced re-read and a watcher event".

## Design
- `crates/vr-remote/src/fs.rs`: `pub enum Listed { Fresh, Stale }` and `pub fn take_listed()`: `RemoteFs::children` records on the calling thread which answer it gave (reset at the start of every call, so an error or `WouldBlock` leaves `None`). `WorkspaceFs::children` (vr-fs, shared by every place kind) is not changed; the answer is decided on the caller's thread, so the per-thread record taken right after the call is exact. fs_cache.rs unchanged (its `Answer` already carries the kind).
- `crates/vr-ide/src/commands/explorer.rs` `list()`: `stale = take_listed() == Some(Stale)`; pending = `checking || (stale && !fin)`; a check's `late_answers` entry also only on `stale`. Elapsed time is kept only where it is a UI budget (an empty root's by-name check is not waited for after a listing that already held the UI).
- New set `owed`: folders with a cache announcement still to come (every `Stale` or `WouldBlock` answer registers one). `note_event` `Modified(p)`: pending → announcement (unchanged); late root answer → unchanged; `owed` → the announcement nobody waits for, taken and dropped (what the "known path" arm did for it before); otherwise an open folder → a change of the folder itself: re-read and `touched` (a late listing of it is not final). Every announcement is consumed once, so chains stay bounded: on a link where every listing is late, a real `Modified(folder)` costs two re-reads (the touched one, then the announced one) and stops.
- `touched` (LT-ANNOUNCE) and fs_cache's queue (LT-LIST) unchanged.
- A `Modified(folder)` that comes while the folder is pending cannot be told from the announcement by the explorer; the cache can: the re-read it starts is `Stale { early: true }` when the notice the folder waits for has not run yet. Such a re-read is not final (the folder stays pending, `owed` set again) and the real announcement re-reads it. Chains stay bounded: `early` is true only when a late ask of the same folder came between the notice and the re-read. Every `Stale`/`Pending` ask gets a notice (fs_cache runs it on success and on error), so `owed` never waits for one that never comes; `sync_places` clears it on a live flip.
- Elapsed time left in `list()`: `late` only feeds `empty_root(dir, late)`, i.e. whether the by-name root check is waited for (UI budget). A check that did not answer keeps the root pending until `take_root_answers` re-reads it with the answer: its own completion signal, no notice needed.
- Scope: fs_cache.rs is outside the board's Files list (needed for the `early` signal; not off limits).

## Files changed (worktree, uncommitted)
- `crates/vr-remote/src/fs.rs`: `Listed`, `LISTED` thread-local, `take_listed()`; `children` resets it at the start and sets it on `Fresh`/`Stale`; unit test `fs_children_tells_a_listing_read_for_the_call_from_the_last_one_kept` (`#[cfg(feature = "testkit")]`).
- `crates/vr-ide/src/remote_explorer_tests.rs`: 4 new tests (below); `remote_explorer_a_check_answer_re_reads_a_late_root_listing_once` setup: `fx.handle.cut()` before the held check is answered, so its re-read gets a real `Stale` answer (it relied on "measured late" counting as "an announcement comes"); oracle (exactly 1 re-read, not pending, not missing) unchanged.
- `crates/vr-ide/src/explorer_tests.rs`: `explorer_rereads_an_open_folder_reported_changed_itself`.
- `crates/vr-ide/src/commands/explorer.rs`: `owed` set (init, pruned on set_roots, collapse, reload error, live flip, under_missing), `list()` decides pending from `take_listed` (`stale`, `early`), `note_event` arms `owed` and open-folder `Modified`, LATE_LISTING / act_loaded docs.
- `crates/vr-remote/src/fs_cache.rs`: `Answer::Stale { listing, early }`; test `fs_cache_a_late_ask_before_an_earlier_ones_announcement_is_early`; the announced re-read in the late-answer test asserts `!early`.
- Backups (BASE-51): `qa-artifacts/LT-FRESH/orig/` = the four files at e756ea2f. Probe: `qa-artifacts/LT-FRESH/probe/` (`run.sh`). Test runner: `qa-artifacts/LT-FRESH/t.sh <log> <cargo args>` (through `$TEAM_BIN/run-heavy.sh`).

## Tests added
- `remote_explorer_a_listing_read_for_its_ask_is_not_pending_however_long_it_took` — Fresh measured late is not pending (row core).
- `remote_explorer_a_folder_replaced_on_the_server_is_read_again` — reviewer's chain (Fresh-late, then real `Modified(box)` with the link held) + no re-read on its own after.
- `remote_explorer_a_late_announced_listing_never_drops_a_change_of_the_folder_itself` / `remote_explorer_a_change_of_the_folder_itself_before_its_announcement_is_never_dropped` — `late_announcement_with` with event `Modified(src)`, both orders.
- `explorer_rereads_an_open_folder_reported_changed_itself` — local tree; a closed folder's `Modified` costs no re-read.
- `fs::tests::fs_children_tells_a_listing_read_for_the_call_from_the_last_one_kept` (vr-remote lib). Also asserts `Stale { early: true }` for a second held call.
- `remote_explorer_a_change_of_the_folder_itself_while_it_waits_is_never_dropped` — R in its own drain while pending (step 4).
- `fs_cache::tests::fs_cache_a_late_ask_before_an_earlier_ones_announcement_is_early`.

## Next steps (explorer.rs, exact) — all done (steps 1-5)
1. Doc of `LATE_LISTING`: now only the UI budget (an empty root's by-name check is not waited for after it); whether a folder waits is told by `take_listed`. `act_loaded` doc: "every listing is measured late".
2. Field `owed: HashSet<PathBuf>` after `touched` (doc: folders with a cache announcement still to come; one nobody waits for is taken and dropped); init in `new`; clear/retain beside `pending` at :581 (set_roots), :865 (collapse), :894 (reload error), :1176 (live flip), :1209 (under_missing).
3. `list()`: `vr_remote::fs::take_listed();` before the call; after it `let stale = take_listed() == Some(Listed::Stale);` and `if stale || WouldBlock { owed.insert(dir) }`; `waiting = Ok(_) => checking || (stale && !fin)`; `late_answers` insert on `stale` instead of `late`; `late` stays only as `empty_root(dir, late)`.
4. `note_event`: pending arm and late_answers arm also `owed.remove(p)`; new arm `Modified(p) if ex.owed.contains(p) => { ex.owed.remove(p); }`; new arm `Modified(p) if ex.expanded.contains(p) => { dirty.insert(p); touched.insert(p); }`; then the existing known/unknown arm.
5. Green: `t.sh green-ide test -p vr-ide --lib -- remote_explorer_ explorer_tests:: touched_tests` (×3 for remote_explorer + 1 loaded), `t.sh green-remote test -p vr-remote --lib`, fs_cache tests; clippy `-p vr-remote -p vr-ide --all-targets -- -D warnings`; `rustfmt --check` on the 4 files. BASE-51: for tests written before code they are red first (red logs); mutation not needed.

## Quick pass 1
Finding (minor, remote_explorer_tests.rs check-answer test): the tail decided "no chain of re-reads" with `heal` + `drain_for(500)`, a time window. Now after `fx.handle.heal()` it calls `held_until_announced(&app, &root)`, applies the held events, `drain_fs_events()`, then asserts the re-read count is 1. The two later tails (settled folder, count 0) were left as they are: they assert no read on a settled folder, not a chain after an announcement.
Proof (BASE-51): explorer.rs copied to qa-artifacts/LT-FRESH/qp1/, the `owed` arm disabled (`if false && ex.owed.contains(p)`), the test went red at remote_explorer_tests.rs:904, file copied back, cmp identical.
Runs: remote_explorer_ 39 passed; 2 concurrent copies both exit 0; clippy -D warnings clean; rustfmt --check clean.
