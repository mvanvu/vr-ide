# LT-ANNOUNCE A late announced re-read is final only when no watcher event changed the folder in the same flush
- Worktree: .worktrees/lt-announce, branch team/lt-announce at 239f4861 (master, includes LT-LIST).
- Copies before any change (BASE-51): qa-artifacts/LT-ANNOUNCE/{explorer.rs,remote_explorer_tests.rs} (= 239f4861).
- Files changed: crates/vr-ide/src/commands/explorer.rs, crates/vr-ide/src/remote_explorer_tests.rs.
- Tests added: see `## Failure cases`.
- Commands run + result: see `## Commands`.
- Deviations from the plan: see below once known.
- Out-of-scope issues noticed: see below once known.

## Progress
- read brief, common.txt, review_LT-LIST.md (a), 04_dev_LT-LIST.md, 04_dev_LT-ROOT.md (announced/late lines, D-LT-1), explorer.rs `list` / `note_event` / `flush` / `flush_dirty` / `take_root_answers`, app.rs `drain_fs_events` / `apply_place_event`, remote_explorer_tests.rs helpers and the late-listing tests.
- plan: per-tree `touched` set filled by `note_event`'s `touch` (Created / Removed / Renamed / unknown-path Modified) and by the Rescan arm, cleared where `dirty` is drained (`flush_dirty`, a section that is not live); `list`: a late listing is final only when the folder is `announced && !touched`. A set (not an order of arms) makes the drain's order of events irrelevant.
- red (qa-artifacts/LT-ANNOUNCE/red.log, HEAD explorer.rs + the 5 new tests): `0 passed; 5 failed` — every one at remote_explorer_tests.rs:943 "the change in src was lost: [\"SSH: devbox\", \"ws\", \"  src\", \"    main.rs\", \"    old.txt\", \"  a.txt\"]" (the right reason: the late announced re-read took the kept listing as final, its own announcement hit the known-path arm).
- fix written in explorer.rs (`touched` field, `touch` + Rescan arm fill it, `list` final = `announced && !touched`, cleared in `flush_dirty` and for a section that is not live); `cargo fmt -p vr-ide` (diffs only in my two files; `--check` exit 0). Fixed copies: qa-artifacts/LT-ANNOUNCE/{explorer.rs,remote_explorer_tests.rs}.fixed. Running: remote_explorer x3, explorer, clippy.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| a late re-read with a kept older listing | remote_explorer_tests.rs (`cut` / `heal`, `reload_all` in …empty_root_check_never_waits…, `apply_place_event` in …outlasts_the_root_check…) | reused: cut link + `reload_all` makes the folder pending with a real cache notice; events given with `apply_place_event`, one flush with `drain_fs_events` |
| re-read counter | explorer.rs `reload_count` (cfg(test)) | reused for the no-chain check |
| per-flush folder set | explorer.rs `dirty` | same lifecycle: `touched` is filled beside `dirty` and cleared where `dirty` is drained |

## Failure cases
- lost update, announcement first (brief): Modified(src) then Created(src/y.txt) in one drain, the re-read late → test remote_explorer_tests.rs::remote_explorer_a_late_announced_listing_never_drops_a_created_file
- event-order dependence (brief): Created(src/y.txt) then Modified(src) in one drain → test …::remote_explorer_a_late_announced_listing_never_drops_a_file_created_before_the_announcement
- the other arms that dirty a folder: Renamed → test …::remote_explorer_a_late_announced_listing_never_drops_a_rename; a change of an unknown path (a create reported as Modified) → test …::remote_explorer_a_late_announced_listing_never_drops_an_unknown_change; Rescan → test …::remote_explorer_a_late_announced_listing_never_drops_a_rescan
- endless re-read chain (the touched re-read is not final, so it waits for another announcement): every new test asserts 0 re-reads in 1 s after the row shows; existing remote_explorer_rereads_a_late_listing_once_per_announcement (1 re-read) unchanged.
- oracle loosening (brief): no existing assert or bound changed (2 s bound of change_on_the_server_shows_within_two_seconds, LT-ROOT `announced > 0 && reads == 1` oracle) → `git diff` of remote_explorer_tests.rs adds tests only.
- UI-thread waits: no new wait (`list` decides from a set lookup) → existing remote_explorer_shows_reading_until_the_listing_arrives, …empty_root_check_never_waits_on_a_hung_link.
- size limits / ownership / auth / crash halfway: n-a (no input, no file written; the set holds expanded folders only and is cleared every flush).
- green (fixed code): remote_explorer x3 34/34, explorer 157/157, clippy clean; two copies of the same test binary at once 34/34 each (lines in `## Commands`).
- red proof of the order and Rescan cases (BASE-51: from explorer.rs.fixed; red-mut.log): M1 `touch` fills `touched` only when the folder was already announced (order-dependent), M2 the Rescan arm fills no `touched` -> `3 passed; 2 failed`: …file_created_before_the_announcement and …a_rescan at :947 "the change in src was lost"; the announcement-first created / rename / unknown-change tests pass under M1 as expected. Restored with `cp explorer.rs.fixed`, `cmp` identical; remote_explorer_tests.rs `cmp` identical to its .fixed copy.
- `ps`: no test binary or cargo of this task left (the cargo runs listed belong to GATE-PUSH and LT-GITDISC).

## Commands (worktree .worktrees/lt-announce, its own target, CARGO_PROFILE_DEV_DEBUG=0, cargo through run-heavy.sh; logs in qa-artifacts/LT-ANNOUNCE/)
```
# red: cargo test -p vr-ide --lib remote_explorer_a_late_announced  (HEAD explorer.rs; red.log)
test result: FAILED. 0 passed; 5 failed   (all at remote_explorer_tests.rs:943 "the change in src was lost")
# related x3: cargo test -p vr-ide --lib remote_explorer  (re1..3.log)
re1 exit 0  test result: ok. 34 passed; 0 failed; 0 ignored; 0 measured; 1775 filtered out; finished in 5.33s
re2 exit 0  test result: ok. 34 passed; 0 failed; ...; finished in 5.37s
re3 exit 0  test result: ok. 34 passed; 0 failed; ...; finished in 5.66s
# two copies at once of the same binary, filter remote_explorer (par1/par2.log; load avg 4-7 with the GATE-PUSH workspace test and LT-GITDISC builds running beside them)
par1 exit 0  test result: ok. 34 passed; 0 failed; ... finished in 5.31s
par2 exit 0  test result: ok. 34 passed; 0 failed; ... finished in 5.35s
# cargo test -p vr-ide --lib explorer  (explorer.log)
explorer exit 0  test result: ok. 157 passed; 0 failed; 0 ignored; 0 measured; 1652 filtered out; finished in 6.15s
# cargo clippy -p vr-ide --all-targets -- -D warnings  (clippy.log)
clippy exit 0  Finished `dev` profile
# cargo fmt -p vr-ide ; cargo fmt -p vr-ide --check
fmt-exit 0   (before: diffs only in remote_explorer_tests.rs, my file)
# mutation M1+M2 (red-mut.log)
test result: FAILED. 3 passed; 2 failed  (…file_created_before_the_announcement, …a_rescan at :947)
```
`git diff --stat`: crates/vr-ide/src/commands/explorer.rs +17/-3, crates/vr-ide/src/remote_explorer_tests.rs +108 (tests and one helper added; no existing line changed).

## Deviations from the plan
- Rescan also fills `touched` (the board row names Created / Removed / Renamed / unknown-Modified): a Rescan stands for watcher events the helper folded away (watch.rs flood window), so a late listing kept from before it can lack the same rows; leaving it out would keep the lost update for exactly the busy case. One line, with its own test (red under M2).

## Out-of-scope issues noticed
- Interaction with LT-FRESH (H2): a re-read of a touched folder that the UI thread measures late but that came Fresh (in time at the cache) now stays pending with no cache notice, as any non-announced late listing already does. Rows shown are correct (Fresh is read after the event); the pending flag stays until the next event of that folder. LT-FRESH (answer kind instead of wall time) removes this too; nothing added here.

## Self-review
- Order: `touched` is a set filled by every arm that dirties a folder because of a change, and read only in `list` during the flush that follows the drain; no arm reads it, so the order of events within one drain cannot change the outcome (both orders tested; M1 shows the test catches an order-dependent version).
- Lifecycle: `touched` is filled only beside `dirty` and cleared where `dirty` is drained (`flush_dirty`) or dropped (a section that is not live), so it never outlives the flush of its events. A `list` of a touched folder before that flush (expand, `note_written_at`) is simply not final when late: conservative, no lost row.
- Bounded: a touched late re-read is not final, so the folder stays pending and waits for the cache's announcement of a fetch sent after the ask (LT-LIST); that announced re-read is final unless a new watcher event touched the folder in its own drain. Re-reads are therefore bounded by watcher events; each new test asserts 0 re-reads in 1 s once settled; remote_explorer_rereads_a_late_listing_once_per_announcement (1 re-read) passes unchanged.
- Root check path: `take_root_answers` marks a root `announced`; if a watcher event touched the root in the same drain, that re-read is late-and-touched, the root stays pending and its next announcement re-reads it (a new check if still empty). Bounded by events as above; the LT-ROOT tests (incl. the narrowed `announced > 0 && reads == 1` oracle) pass unchanged.
- `late_answers` handling and `checking` are untouched; a non-remote tree never reaches the late branch (`is_remote()`).
- No new wait on the UI thread: one `HashSet::contains`.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only explorer.rs and remote_explorer_tests.rs changed (`git diff --stat`); nothing under crates/vr-remote |
| BASE-3 | pass | 5 new tests red on HEAD for the right reason (red.log :943); order + Rescan cases red under M1/M2 (red-mut.log :947) |
| BASE-6 | pass | comments say what the code does |
| BASE-14 | pass | every cargo run as a background task; no polling |
| BASE-15 | pass | stopped nothing; no pkill |
| BASE-16 | pass | Reuse table: cut/heal, reload_all, apply_place_event, reload_count, `dirty` lifecycle reused |
| BASE-19 | pass | notes from the start, progress per step |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | `cargo clippy -p vr-ide --all-targets -- -D warnings` exit 0; `cargo fmt -p vr-ide --check` exit 0 (brief's commands) |
| BASE-38 | pass | `cargo fmt -p vr-ide` changed only my two files (the check listed diffs only in remote_explorer_tests.rs) |
| BASE-51 | pass | HEAD copies before any change; .fixed copies before the mutation; restored with cp, `cmp` identical |
| BASE-54 | pass | logs only in qa-artifacts/LT-ANNOUNCE; build in the worktree's own target |
| COST-5 | pass | nothing of this task left running (`ps`) |
| COST-8 | pass | batched reads; edits with the Edit tool; one perl for the mutation |
| COST-26 | pass | related sets only: remote_explorer, explorer |
| COST-31 | pass | Failure cases each with a test or n-a, incl. the brief's lost update, event-order dependence, oracle loosening |
| USER-13 "vr-ide code is the primary decision maker" | pass | finality decided in code from the set |
| USER-20 "there is NO one-Rust-build-at-a-time rule in this repo" | pass | revised: cargo through run-heavy.sh, two copies at once for the load run |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects" | pass | test data `src`, `y.txt`, `old.txt`; generic comments; no other project, host or account named |
n-a: USER-22 (nothing removed).
LOST-UPDATE (brief): pass — a late listing of a folder a watcher event touched in the same flush is never final; 5 tests (Created in both orders, Renamed, unknown Modified, Rescan), red on HEAD.

## Quick pass 1
- Finding: `set_roots` did not prune `touched`. Fix: `self.touched.retain(|p| kept(p));` beside the other per-root prunes in crates/vr-ide/src/commands/explorer.rs.
- Test: `touched_tests::set_roots_keeps_touched_folders_only_under_the_remaining_roots` (same file; `touched` is private). Red on the unfixed code (left `[/ws/a/src, /ws/b/src]`), green with the fix. Copy at qa-artifacts/LT-ANNOUNCE/qp1/explorer.rs, restored and cmp-checked.
- remote_explorer x3: 34 passed each; explorer_tests:: 91 passed; clippy -D warnings clean; rustfmt --check (edition 2024) clean.
- Commit denied by the guard (BASE-24); file left uncommitted.
