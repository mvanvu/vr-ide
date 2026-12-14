# Review LT-ROOT (commit 0fa93e28, base 0ac123e6)

Tools available: Read, Bash (read-only use), Write (this file only), Skill, SendMessage, SubagentHandback. No cargo run (per brief).

## Findings

[major] crates/vr-ide/src/commands/explorer.rs:689 — the check-answer re-read is flagged `announced` and swallows the real listing's late answer (lost update)
Scenario: an expanded section root whose cached listing is empty (L0) gets server files → `Created` → re-read → `Cache::list` starts fetch F1, waits 300 ms, returns `Stale(L0 empty)` and sets the notice → `late`, empty root → check C1 starts (no wait), root pending. The helper runs each stream on its own thread, so C1 can answer before F1 does. On the next pass `take_root_answers` inserts `announced` + `dirty`. The re-read joins the F1 still in flight (`fs_cache.rs:130`), times out again and returns `Stale(L0 empty)`. Because `announced` is true, `waiting` is false and `pending` is removed. When F1 lands, its `Modified(root)` hits the "unknown path" arm in `note_event`. The root has no listed parent, so `is_none_or` counts it as known and nothing is re-read. The root shows empty while the server has files, until some unrelated event touches it. Before this diff, `announced` meant "the cache now holds the answer" (set only by a real announcement). The answer re-read breaks that: the Stale listing it takes as final predates the fetch still on its way. The timing window is narrow but reachable on the loaded/slow links this task targets.
Fix: only treat the answer re-read as final for the check, not for the listing. Example: when `list` takes a `root_answers` entry and its own listing is `late`, record the root in a `late_settled` set (cleared with the other sets on collapse / `set_roots` / `sync_places`). In `note_event`, handle `Modified(p)` with `late_settled.remove(p) && expanded.contains(p)` like the pending arm (`announced` + `dirty`). That gives one bounded, final re-read. The H2 Fresh-but-late case keeps settling, because no notice comes and the entry just stays. Add a test in which the listing fetch outlasts the check (for example a cfg(test) seam that delays the List stream) and the root's new file row still appears.

[minor] crates/vr-ide/src/commands/explorer.rs:958-972 — `root_answer` was inserted between `list_on`'s doc comment and `list_on`
Scenario: rustdoc and readers now attach "`dir` of root `root` listed through `fs` …" to `root_answer`, and `list_on` has no doc comment.
Fix: move `root_answer` (with its own `///` line) above the `list_on` doc block.

[minor] crates/vr-ide/src/commands/explorer.rs:1124-1128 — the `under_missing` cleanup in `sync_places` does not drop `root_checks` / `root_answers`
Scenario: a root on the saved missing list can keep a `root_answers` entry, left there when its answer re-read returned `WouldBlock`. If the root is later listed empty again, that stale answer is used, and an old `gone=true` would mark a restored root missing. Very narrow. `root_checks` cleans itself, since `take_root_answers` skips roots that are not expanded.
Fix: add `s.tree.root_checks.retain(|p, _| !under_missing(p)); s.tree.root_answers.retain(|p, _| !under_missing(p));` next to the other retains.

Checked and fine: the UI never waits twice on one check (`waited` → zero wait). `take_root_answers` waits zero. The re-read chain is bounded: the answer re-read never starts a new check, and every later check needs an external event. `root_checks` / `root_answers` are cleared on collapse, `set_roots`, live/offline change, and when a root lists files or errors. The `app.rs` condition only adds passes while a check is on its way (at most `browse`'s 30 s). The missing mark on the late path matches the in-time path (`reload` `Err(_) if is_root`).

## Oracle agreement per changed test
- `select` helper (waits up to 10 s for the row): agree. It is a settle step before an action, and no test uses `select` to assert that a row is present or absent at once; the operations/dialog oracles (server state, decoy untouched) are unchanged.
- `remote_explorer_rereads_a_late_listing_once_per_announcement` (500 ms sleep replaced by holding events until `Modified(src)`, then cut + apply): agree. The `main.rs` row and "exactly 1 re-read" oracles are unchanged and still catch both a lost late answer and a re-read chain. The re-read is now late for certain rather than by timing luck.
- `remote_explorer_empty_root_check_never_waits_on_a_hung_link` (code unchanged, now takes the late-listing path): agree. The `< 2 s` and `!missing` asserts still catch a UI wait on the 30 s `browse`.
- New `a_late_root_check_still_marks_the_missing_root`, `a_late_listing_of_an_empty_root_still_checks_it`, `a_late_root_check_lands_without_a_local_watcher`, `a_late_check_of_an_empty_root_settles_with_one_re_read`: agree. Each was proven red by mutation A/B in the notes. None covers the major finding's ordering, where the check beats the listing fetch.

## LT-LISTWAIT opinion
Leaving `change_on_the_server_shows_within_two_seconds` (2.028 s, non-empty root, so no root-check code runs) for LT-LISTWAIT is right: the cause is in `fs_cache` (a fresh fetch per announced re-read and per-folder waits on the UI thread), outside this task's files, and the 2 s oracle stays as written.

## Files read
- diff 0ac123e6..0fa93e28 (app.rs, commands/explorer.rs, remote_explorer_tests.rs)
- crates/vr-ide/src/commands/explorer.rs: `set_roots`, `list`, `empty_root`, `expand`, `collapse`, `reload`, `push_children`, `sync_places`, `ensure_loaded`/`load_root`, `note_event`, `flush`, `note_written_at`
- crates/vr-ide/src/app.rs: `drain_fs_events`, `apply_place_event`, the `missing_root_notice` caller
- crates/vr-ide/src/event_loop.rs: `poll_interval`, `background_pass`
- crates/vr-ide/src/remote_explorer_tests.rs: helpers, the changed and new tests
- crates/vr-remote/src/fs_cache.rs: module doc, `Cache::list`
- crates/vr-remote/src/fs.rs: `browse`; crates/vr-server/src/dispatch.rs: `route`
- $TEAM_WS/04_dev_LT-ROOT.md

## Rule check LT-ROOT
| Rule | Status | Evidence |
|---|---|---|
| Correctness / concurrency (late answers, UI-thread waits, re-read chains, cleanup) | fail | Major: explorer.rs:689 (a late answer acts on a stale listing, a later update is lost); minor: sync_places:1124 cleanup. UI waits and chain bound: pass |
| Test oracles never loosened | pass | Oracle agreement above |
| cfg(test) seam fires only in tests | pass | `LOADED`, `act_loaded` and both `if` blocks in `root_check_wait` / `late_listing` are `#[cfg(test)]`; thread-local, so parallel tests are unaffected |
| USER-13 (code decides retries) | pass | re-read and check start decided in `list` / `take_root_answers`; no model involved |
| USER-21 (no user's projects, hosts, etc. in code/tests) | pass | test data `devbox`, `ws`, `decoy.txt`, `here.txt`, `a.txt`; comments generic |
| COST-31 (failure cases vs diff) | fail | "lost updates" case marked covered, but the check-before-listing ordering loses the update (major above) |

CHANGES_REQUESTED — the check-answer re-read is taken as final while the root's listing is still on its way, so that listing's late answer is dropped (lost update).

## Round 1 re-check (3a122e6f)

Tools available: Read, Bash (read-only use), Write, Skill, SendMessage, SubagentHandback. No cargo run.

### Round-0 findings
- [major] lost update when the check answers before the listing: closed. The answer re-read records `late_answers` when its listing is late and Ok. The listing's `Modified(root)` now reaches the new arm (explorer.rs:1957) instead of the known-path arm, and re-reads once with `last: true`. I traced it: R2 is Stale and empty, so it records. When F1 lands, R3 is Fresh. If R3 has files, the `other` arm drops the answer. If R3 is still empty, it uses the answer and records nothing more. The new test `a_listing_that_outlasts_the_root_check_still_shows_its_files` covers exactly this ordering (held check, cut link). It is red 3/3 without the fix for the right reason (:840).
- [minor] `list_on` doc: closed.
- [minor] `under_missing` cleanup: closed (`root_checks`, `root_answers`, `late_answers`).

### Oracle ruling: `a_late_check_of_an_empty_root_settles_with_one_re_read` (`reads == 0 || (announced > 0 && reads == 1)`)
I agree. This test was added to catch three things, and each is still caught:
1. A check/re-read chain: with the knob, every listing is late, so a chain gives 2 or more reads in 1 s and fails.
2. A re-read with no event behind it: no announcement still requires 0.
3. A root left pending or wrongly marked missing: these asserts are unchanged.

The new branch allows exactly the one re-read the round-0 major fix needs. That re-read happens when a real fetch of the root outlasts LIST_WAIT under load, and a correct implementation must do it. Keeping `== 0` would make the test fail at random on correct code. In this test only cache notices produce `Modified(root)`, since no server watch runs, so `announced` measures what it claims. The round-0 lost-update class is now covered by the new test, not this one, so moving it there loses nothing. One residual weakness: `drain_counting` is not the event loop (minor below).

### Findings

[major] crates/vr-ide/src/commands/explorer.rs:637 — the "at most one extra re-read" bound (`last`) has no test that goes red without it
Scenario: remove `.filter(|a| !a.last)`. Every test stays green:
- The new test's R3 is not late (no knob), so it records nothing.
- The settles test only gets a `Modified(root)` under a load spike.

With that regression, a slow link chains: each late announced re-read records again, and the next fetch notice re-reads again. That is the "unbounded re-read chain" failure case the notes claim is covered. The notes say forcing it "needs another seam in vr-remote". It does not: the new test already injects watcher events through `apply_place_event`.
Fix: add a test with `act_loaded(true, true)` (every listing late) and `hold_root_checks()` on an empty root. Show it, wait for pending, then `answer_held_root_checks(false)` and wait until it is not pending. Take `reload_count`, then apply `FsEvent::Modified(root)` twice, with a `drain_for` after each. Assert exactly 1 re-read. Without the `last` filter the second injection gives 2, so the test is red. Prove it red with that mutation.

[minor] crates/vr-ide/src/remote_explorer_tests.rs:805-826 — `drain_counting` says "as the event loop does" but it is not the loop's drain
Scenario: it takes only the SSH place's channel. It skips `fs_rx` (the local watcher), `sync_explorer_watches` and `sync_mode`, which `drain_fs_events` runs, and it calls `flush` even when the loop would return early. A re-read that the loop's own path would start is therefore not exercised in the 1 s window the oracle judges.
Fix: keep `app.drain_fs_events()` and count the root's announcements in a cfg(test) counter in the new `note_event` arm (or in `on_place_event`). Otherwise, also drain and apply `fs_rx` and fix the doc line.

Checked and fine:
- A lingering `late_answers` entry (Fresh-but-late R2, no notice) is dropped by any later listing of the root. A deletion arrives as `Removed`/`touch`, which goes through `list`.
- A `gone` answer (Err) never records.
- `pending` and `late_answers` are mutually exclusive after `list`.
- The seam is cfg(test) and thread-local, and libtest runs each test on its own thread.

## Files read
- `git show 3a122e6f`; `git log 0ac123e6..3a122e6f`
- crates/vr-ide/src/commands/explorer.rs: `list`, `empty_root`, `start_root_check`, `take_root_answers`, `note_event`
- crates/vr-ide/src/app.rs: `drain_fs_events`, `drain_place_events`, `apply_place_event`
- crates/vr-ide/src/remote_explorer_tests.rs: `drain_for`, the root-check tests, `drain_counting`, the new test
- $TEAM_WS/04_dev_LT-ROOT.md (round 1); $TEAM_WS/review_LT-ROOT.md (round 0)

## Rule check LT-ROOT
| Rule | Status | Evidence |
|---|---|---|
| Round-0 findings closed | pass | major: `late_answers` + note_event arm, new test red 3/3 → green; both minors fixed in the diff |
| No weaker oracle without written agreement | pass | ruling above: agree; every defect class is still caught, and the lost-update class moved to the new test |
| COST-31 (each failure case has a red test) | fail | the lost update has one (:840) and the late "still there" missing root has one (round 0). The re-read chain bound (`last`, explorer.rs:637) survives its mutation in every test (major above). Root check state after its folder is removed (`under_missing`) is marked n-a with a reason; the fix is present, so that is a note only |
| BASE-32 | pass | the diff and notes keep to the task's two files; no unrelated change |
| USER-21 | pass | test data `devbox`, `ws`, `decoy.txt`, `new.txt` |

CHANGES_REQUESTED

## Round 2 re-check (8ea63981)

Scope: the two round-1 findings, on `git show 8ea63981` only. No suites run.

### Round-1 findings
- [major] the `last` limit had no red test: closed. `remote_explorer_a_check_answer_re_reads_a_late_root_listing_once` (remote_explorer_tests.rs:864) runs with every listing late (knob) and the check held. After the check's answer settles the root, it injects `Modified(root)` twice and drains the loop after each. Traced with the fix: the first event hits the `late_answers` arm, and R3 uses the answer with `last: true`, so it records nothing. The second event hits the known-path arm, so there is no re-read: 1 read. Without `.filter(|a| !a.last)`, R3 records again (late by the knob) and the second event re-reads too: 2 reads, which is the reported red "left 2, right 1". So the test is red for the right reason.
- [minor] `drain_counting` was not the loop's drain: closed. It is removed, the settles test uses `drain_for` (`App::drain_fs_events`), and announcements are counted by the cfg(test) `LATE_ANSWERS` counter in the `late_answers` arm.

### Oracle ruling: `announced` now counts only the announcements the `late_answers` arm took
I agree, and the oracle is narrower, not looser. The arm fires only on a `Modified(root)` event, so every run the new count excuses was also excused by the old count of every `Modified(root)` off the place channel. Some runs the old count excused are no longer excused: a re-read after a `Modified(root)` that went through another arm now has to be 0. Every defect class still fails:
- A re-read with nothing behind it still requires 0 reads.
- A chain gives 2 or more reads.
- Pending and missing are still asserted.
- The lost update and the `last` limit each have their own red test.

Note (not a finding): in the new test, a real cache notice of R2's fetch that lands before `before` is taken would use up the `late_answers` entry and give 0 reads. That needs a fetch slower than LIST_WAIT right then. The developer reports 9/9 runs green under 24 busy loops, so I leave it as a note.

## Files read
- `git show 8ea63981`; `git log -3 team/lt-root`
- the earlier rounds' reads (round 1 above) for `list`, `note_event`, `drain_fs_events`

## Rule check LT-ROOT (round 2)
| Rule | Status | Evidence |
|---|---|---|
| Round-1 findings closed | pass | major: new test :864, red without the `last` filter (2 vs 1), green with it; minor: `drain_counting` removed, `drain_for` + `late_answer_count` |
| No weaker oracle without written agreement | pass | ruling above: agree; the excused set is a subset of round 1's |
| COST-31 (each failure case has a test red without the fix) | pass | lost update :840; late "still there" missing root (round 0); re-read chain limit :864; `under_missing` cleanup n-a with a reason, fix present |
| BASE-32 | pass | only explorer.rs (cfg(test) counter) and remote_explorer_tests.rs changed |
| USER-21 | pass | test data `decoy.txt`, `devbox`, `ws` |

APPROVED
