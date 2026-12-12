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
