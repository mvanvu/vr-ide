# Review DC — Disk Cleanup: Clean all, sizes to free, measured freed (commit 335bd07)

## Files read
All 22 files of `git show 335bd07` read: cleanup/cat/{docker,mod,projects,projects_tests,tools}.rs, commands/{cleanup,cleanup_tests,dialog}.rs, ui/cleanup_view.rs, i18n/{en,vi}.toml, the 8 snapshots, README.md, docs/{cleanup,commands}.md. I also opened these callees: `ready`/`clean` (docker.rs), `probe_out`/`exec_with` (mod.rs), `run_pass`/`scan_pass`/`confirmed` (cleanup.rs), `dialog::answer`, `monitor::disk_usage`, the footer and status code in `render`.

## Findings

[major] crates/vr-ide/src/commands/cleanup.rs:760 — Clean all deletes with no confirm when every row is regenerable (D129, AC-D4, leader ruling)
Scenario: the list holds only `auto` rows (dangling images, target/ folders, caches, or tagged images the user set to `auto`). One stray `c` press, or one click on Clean all, starts deleting gigabytes at once. It also deletes rows the user had unchecked, and no list is ever shown. Clean selected… with the same rows does ask. The test `cleanup_view_clean_all_with_only_regenerable_items_runs_without_a_question` (cleanup_tests.rs:1485) locks in this behaviour, and docs/cleanup.md, README and docs/commands.md say "runs at once".
Fix: always open one confirm with the total, e.g. "Clean all: remove N items (size)?". The buttons are [Remove all, Cancel], with Cancel selected. When there are data-holding rows, keep the current list with sizes and the extra "Only the regenerable ones" button. Turn the test into "asks once, Enter cancels, Remove all runs", and fix the three docs.

[major] crates/vr-ide/src/cleanup/cat/mod.rs:193, projects.rs:575, tools.rs:1032, commands/cleanup.rs:1428-1435 — The measured freed size is a whole-disk delta, so it can be wrong in both directions
Scenario A (shows too little): on btrfs (Fedora's default) and ZFS, space from deleted files only comes back at the next transaction commit (btrfs: about every 30 s). The after-reading taken right after the deletion sees about the same `f_bavail` as before. A 5 GiB target/ folder then shows "removed · freed 0 B", and the total reads 0 B.
Scenario B (shows too much): any other process that frees space on the same disk during the item inflates that item's number. Examples: a cargo build deleting temp files, browser cache eviction, or another client pruning on a shared docker endpoint. A category-level refusal is affected too: docker "command changed since the scan" still takes both readings, so a removal that never happened can show "· freed 300 MiB" (cleanup_view.rs:118).
docs/cleanup.md:82 and the comment above `freed` claim the number can be "smaller, never larger". That is false.
Fix: cap each measured value at the item's bound, `min(delta, item.bytes)`, when the size is exact or an "up to" bound. Show freed only when the clean actually ran an action (Done, Failed, Stopped), never for a refusal. On Free readings, call `syncfs` on the measured directory before the after-reading; that commits btrfs. Better still, for folders vr-ide walks itself, measure the folder's remaining size rather than the free space of the whole disk. Correct the docs sentence.

[minor] crates/vr-ide/src/cleanup/cat/docker.rs:810 — Docker readings are not pinned to the endpoint the clean used
Scenario: the user runs `docker context use other` during a long run. The before-reading, the clean and the after-reading each call `ready()` separately, and the carried reading can come from a different daemon. The freed value is then a difference between two daemons' `Images` sizes.
Fix: have `Reading::Used` carry the endpoint host, and make `freed()` return None when the hosts differ. Drop the carried reading when the host changes.

[minor] crates/vr-ide/src/commands/cleanup.rs:1428-1433 — Failing `system df` readings eat into the 30-min run box
Scenario: on a daemon with large volumes, `docker system df` (which also sizes volumes) runs past ITEM_PROBE. Each docker item then spends up to about 2 × (context inspect + 10 s) on readings that return nothing. With 40 tagged images that is over 10 minutes of the box. The data-holding rows run last, so they end as "no time".
Fix: after the first failed docker reading, stop taking docker readings for the rest of the run, or take one reading per run of consecutive docker items.

[minor] crates/vr-ide/src/cleanup/cat/projects.rs:573 — `reading_at` was inserted under `parse_key`'s doc comment
"/// The key's dev, ino and path." now documents `reading_at`, and `parse_key` has no doc. Fix: move the new function above that doc line.

[minor] crates/vr-ide/src/i18n/en.toml:1378 (and vi) — `r rescan` was removed from the key help at every width, although 120 columns has room for it. Fix: use a short help text at 80 columns and keep `r rescan` in the full text.

Focus checks with no finding:
- Clean all never takes a blocked row: `cleanable()` filters on `checkable`, `run_pass` refuses rows that are blocked or turned off, and the clean-time probe and lock checks run per item, so a stale scan cannot slip through.
- Clean all is unreachable while measuring: it needs `editable()`, which means Phase::Listed.
- The dialog's default is Cancel.
- `system df` is a read-only probe, and no new action argv was added.
- The hand-written snapshots match the render code: I checked button and key positions, total line at foot-2, the "↓ n more" counts, and the title cut "docker imag…".

## Rule check DC
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | Diff limited to the board row's files |
| BASE-2 | pass | `Category::reading` has a default; no contract changed |
| BASE-6 | pass | Comments in English and explain why (one misplaced doc line, minor above) |
| BASE-7 | n-o | No commit by the developer |
| BASE-8 | n-o | No dependency change |
| BASE-9 | pass | Docker reading goes through `ready`/`socket_ok` and pinned env; output parsed strictly and capped |
| BASE-16 | pass | Reuse table checked: free_bytes, ready, probe_for, items_size, ConfirmDialog |
| BASE-20 | pass | `progress()` callers updated (grep: cleanup.rs, cleanup_view.rs) |
| BASE-22 | pass | `cleanup.*` keys follow their neighbours |
| BASE-23 | pass | Key `c` and button path both tested |
| BASE-25 | pass | USER-20 batch mode: one `cargo check`, exit 0 |
| BASE-32 | **fail** | D129 "only after the user's confirm" loosened for regenerable-only Clean all (major 1) |
| BASE-35 | **fail** | AC-D4 / D129 via major 1; USER-13 holds |
| BASE-38 | pass | rustfmt run on the changed files only |
| BASE-45 | pass | AC-D1..D4 match the spec's Addendum 2 |
| BASE-47 | pass | Readers of freed (title, total line, summary notice, result lines) all switched to `freed_text`; listed in the notes |
| BASE-12/21/26-28/30/33/36/37/39/42/44/46/48/52/53/55 | n-o | Not touched by this task |
| AC-D1 | pass | Total line sums every checkable row and never a blocked one; "measuring…" heads; scan runs off the UI thread (tests + measuring snapshot) |
| AC-D2 | **fail** | Data-holding rows: one confirm with sizes and Cancel default, pass. Regenerable-only: no confirm, fail per leader ruling |
| AC-D3 | **fail** | Measured per item and in total with failure reasons, but the btrfs/ZFS under-read and concurrent-writer inflation make "measured" wrong (major 2) |
| AC-D4 | **fail** | D129 loosened (major 1); otherwise no volumes, no sudo, no new action, low priority hold |
| USER-13 | pass | Code decides which rows, the order, when to ask, and the measurement |

CHANGES DC — 0 blocker, 2 major, 4 minor

## Re-check (fix round 1)
Diff read: `git show b56d751`, all 18 files (code, tests, 2 snapshots, i18n, README, docs). Opened `shutdown_within`/`EXIT_WAIT` (cleanup.rs:873-935) and `prio::TERM_GRACE` to follow the new wait.

Earlier findings:
- **M1 Clean all without confirm**: fixed. `ask_clean_all` always opens one ConfirmDialog with the count and total; buttons are [Remove all, Cancel] with Cancel selected. With no data rows the action carries an empty `regenerable`, so Chosen(1) (= Cancel) hits the guard and runs nothing. The test was flipped (`…asks_once_with_the_total`) and the docs match.
- **M2 freed is a whole-disk delta**: fixed in substance.
  - `freed(item, …)` caps at `item.bytes`; only docker items of unknown size are uncapped.
  - Freed is shown only when the action ran (Done/Failed/Stopped).
  - The after-reading is skipped when there is no before-reading.
  - `syncfs` runs before free-space readings.
  - The false "never larger" sentence is gone.
- **Minor: docker endpoint not pinned**: fixed. `Reading::Used(_, host)`, and `freed` returns None across hosts; the carried reading is covered too.
- **Minor: failing `system df` eats the run box**: fixed. `costly_reading` plus `unread` turn docker readings off for the run after the first failure.
- **Minor: `reading_at` doc placement**: fixed.
- **Minor: `r rescan` dropped**: fixed. Full help at 120 columns, short help at 80. I checked the hand-edited 120x40 snapshots against `render`: full help is 69 cells, left room is 70, so it starts at x = 50, and the row keeps 4 spaces after "Close". Matches.

New finding:

[major] crates/vr-ide/src/cleanup/probe.rs:393-417, commands/cleanup.rs:626-631 — The after-reading's `syncfs` wait ignores Stop and can push quit past EXIT_WAIT
Scenario: the user quits during a `target/` or cache removal. `shutdown_within` sets stop and waits `EXIT_WAIT` = TERM_GRACE (3 s) + 2 s = 5 s. The item ends `Stopped`, so `ran` is true, and the after-reading calls `commit_fs`. That blocks the worker for up to `COMMIT_WAIT` = 5 s. syncfs right after a large unlink, or with other processes' dirty data on btrfs/ext4, easily takes more than 2 s. Up to 3 + 5 = 8 s is more than the 5 s EXIT_WAIT. Quit then reports "cleanup unfinished", and the process exits before the log gets that item's `view: result` and `view: run ends` lines. That is exactly what `shutdown_within` exists to prevent. A plain Stop in the view is also delayed by up to 5 s. The tests use `FakeProbes` (commit is a no-op), so the gate cannot see this. Docker readings are not affected, because their probes are cut by the stop flag.
Fix: when `ctx.stop` is set, skip the commit, or skip the after-reading so a stopped item reads "freed size not measured". Also make `commit_fs` wait in about 50 ms slices that check the stop flag, so a commit already in flight does not hold the worker after Stop. Add a test with a probe whose `commit_frees` blocks: Stop, then assert the worker ends within EXIT_WAIT and the log has "run ends".

Nit (not blocking): every free-space item now gets two syncfs calls (before and after). The cap already bounds a baseline that was not committed, so committing only before the after-reading would halve the forced writeback on a busy disk.

## Rule check DC (fix round 1)
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | Diff stays in the task's files plus a defaulted `commits` field on FakeProbes |
| BASE-2 | pass | `commit_frees` and `costly_reading` have defaults |
| BASE-6 | pass | Comments in English and explain why |
| BASE-16 | pass | rustix `syncfs` (existing dependency), `cat::size_unknown` shared with the view |
| BASE-20 | pass | `freed`/`Reading` callers all updated; `keys_text` has a single caller |
| BASE-23 | pass | Key and button both open the dialog (`asks_once` test) |
| BASE-32 | pass | D129 restored: Clean all removes nothing before the confirm |
| BASE-35 | pass | USER-13, USER-4 (syncfs changes no setting), USER-5 (one key `c`) |
| BASE-38 | pass | rustfmt on the changed files only |
| BASE-47 | pass | `Entry.freed` readers unchanged; refusals now carry None |
| AC-D1 | pass | Unchanged since round 0 |
| AC-D2 | pass | One confirm always, with the total; data rows listed with sizes |
| AC-D3 | pass | Capped, only when run, same endpoint, commit before reading (the quit regression above is filed under the quit contract, not AC-D3) |
| AC-D4 | pass | Confirm restored; readings read-only; no volumes, no sudo, no new action |
| USER-13 | pass | Code decides when readings count, the cap, and when docker readings stop |

CHANGES DC — 0 blocker, 1 major (new: syncfs wait vs Stop/quit), 0 minor open; M1, M2 and the 4 minors fixed

## Re-check (fix round 2)
Diff read: `git show 2c3881d`, all 10 files (cat/{mod,docker,projects,projects_tests,tools}.rs, probe.rs, cleanup/tests.rs, commands/{cleanup,cleanup_tests}.rs, docs/cleanup.md).

- **Major (syncfs wait vs Stop/quit)**: fixed.
  - `reading_of` takes no reading once `ctx.stop` is set. It checks before the reading and again after it, so a reading that Stop cut is dropped. A cut docker reading no longer switches docker readings off for the run.
  - `free_reading` skips the commit and the reading when stopped.
  - `commit_fs` returns at once when stop is set, and its wait now runs through `recv_unless_stopped` in `STOP_SLICE` = 50 ms slices. Stop or quit is held back by at most about 50 ms plus one `statvfs`.
  - The test `cleanup_view_quit_during_a_removal_never_waits_for_a_commit` uses a commit that hangs for 2 × EXIT_WAIT and does not end on stop. It asserts that `shutdown_within` returns inside EXIT_WAIT, that the log has the result and "view: run ends", and that freed is None.
  - The test `…stop_during_a_commit_ends_the_run_at_once_unmeasured` covers Stop during a commit that is already running.
- **Nit (two syncfs per item)**: fixed. With `Moment`, only the After reading commits; the cap bounds an uncommitted baseline. The tools test asserts one commit per item.
- **Developer's reading, accepted**: a stopped item has freed = None.
  - An item that ended `Stopped` keeps "stopped, not removed" with no size. `mark_text` adds "not measured" only to Done rows, so a number is never shown for something the view says was not removed. Its leftovers go to "Pending removal" for the next run.
  - A Done item whose after-reading Stop cut shows "removed · freed size not measured", and the total reads "at least …".
  - Both are honest under AC-D3 ("measured, not the estimate").
- New issues: none found. `Moment` was added to every `reading` implementation and caller (docker, projects, tools, the fakes). Docs updated ("Stop and quitting never wait for a reading").

## Rule check DC (fix round 2)
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | Diff limited to the cleanup readings, probe, run_pass, tests and the docs |
| BASE-2 | pass | `Category::reading` gained `Moment`; every implementation and fake updated |
| BASE-6 | pass | Comments in English and explain why |
| BASE-20 | pass | `commit_frees` and `reading` callers all updated |
| BASE-32 | pass | D129 confirm unchanged since round 1 |
| BASE-35 | pass | USER-13 holds; USER-14 low priority holds (commit thread inherits nice/idle IO, fewer commits) |
| AC-D3 | pass | Stopped item not measured, cut reading never shown as a size; capped and same-endpoint as in round 1 |
| AC-D4 | pass | Read-only readings; no new action |
| USER-13 | pass | Code decides when to read, commit and stop reading |

APPROVED DC — 0 blocker, 0 major, 0 minor open
