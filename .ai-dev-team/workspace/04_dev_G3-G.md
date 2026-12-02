# G3-G GATE3 fix round (git + forget) — fix, be
Worktree .claude/worktrees/g3g (team/g3g from team/batch 8299bda).

## Progress
- started: notes created
- read: 05_qc_report.md `## GATE3`, gate3/clippy.log, gate3/test.log, 04_dev_P5-C.md (C-2, P5-U), 04_dev_P5-S.md, git.rs set_roots/watch_repo/watchable/git_watcher, vr-remote fs.rs open_root/root_of/locate, watch.rs RemoteWatchSet::add, app_workspace.rs add_server_root, remote_git_tests.rs (both C-2 tests, add_place)
- code: forget.rs collapse; remote_git_tests.rs test setup + wait_watched; rustfmt rc=0
- check: one queued `cargo check --workspace --all-targets` (result below)

## Finding 1: clippy::collapsible_if, crates/vr-ide/src/remote/forget.rs:258 — fixed
`helper_plan`: `if known_server(s) { if let Some(o) = shared_with(..) { return .. } }` collapsed to
`if known_server(s) && let Some(o) = shared_with(app, id, &s.install_id) { return .. }` (same
evaluation order, same return). Rest of P5-S's forget.rs hunk (bb3cf0f) read for the same kind of
pattern: `holder` (if-let then a find chain), `unmatched_other` (let-else, then_some),
`delete_recovery` (let-else on a tuple, `if files.is_empty()`, `if let Some(h)` early return,
`if !now.contains(f) { continue; }`), `answer` (`if let Some(other) = kept_for.or(..)`) — no other
nested `if` / `if let` with a lone inner `if`, so no other collapsible_if hides behind the first.
No clippy run (USER-20); found by reading.

## Finding 2: remote_git_worktree_git_dirs_follow_the_places_folders — test defect, test fixed
Cause (test setup, not product): crates/vr-ide/src/remote_git_tests.rs (old :508-510) opened the
main repo's folder with `RemoteFs::new(server.remote.clone()).open_root(&srv.dir)`, a throwaway
`RemoteFs`, not the one the place's `PlaceFs` wraps (`add_place` built its own `RemoteFs` inside
and kept no handle). A `RemoteFs`'s open folders are per instance (`self.sh.roots`,
crates/vr-remote/src/fs.rs:606-650), and a server watch names its path by an open folder of
the place's own file system: `RemoteWatchSet::add` -> `item_of` -> `Shared::locate` ->
`root_of` (crates/vr-remote/src/watch.rs:447-449, 468-470; fs.rs:293, 313-330) returns
`Unplaced::NotInRoot` for `<srv>/.git/worktrees/wt`, so `watch_repo`'s `w.watch_dir(d)`
(crates/vr-ide/src/git.rs:1347-1351) failed, the path never entered `flat_watches`, a
`git.watch_failed` warning was pushed, and the wait for `.git/worktrees/wt` in
`watched_git_paths()` could never hold: deterministic 15 s timeout, as the gate saw.
In the product the folder is opened on the place's own file system (`App::add_server_root`,
crates/vr-ide/src/app_workspace.rs:316-333, `live.server`), so the product path is the one the
fixed test now takes.

P5-U did not break C-2 (read git.rs:924-956, 1295-1340): adding `srv` to a place on `[wt]` makes
`sync_places` call `set_roots(paths=[wt, srv])` with `before=[wt]`; the kept worktree entry gets
`watch_repo(.., Some([wt]))`; `kept=[wt]` (still open), `was(p)` = below `wt`; nothing is stale
(no watches yet); `dirs` = `{<srv>/.git/worktrees/wt, <srv>/.git}` both `watchable` (below
`srv`), `refs=<srv>/.git/refs` watchable, none below `wt` so none filtered by `was` -> all three
are asked. So set_roots does re-run watch_repo for kept entries on a folder change and the
git dirs are asked; only the watch call itself failed, for the reason above.

Fix (crates/vr-ide/src/remote_git_tests.rs only; oracles unchanged):
- new helper `live_place(app, server, root, exec) -> (PlaceId, Arc<RemoteFs>)`: the live branch
  of `add_place` moved here unchanged, returning the `RemoteFs` the place's `PlaceFs` wraps;
  `add_place(.., live=true, ..)` now returns `live_place(..).0` (same construction, every other
  caller unchanged).
- the C-2 test takes `(id, fs) = live_place(..)` and opens the main repo's folder with
  `fs.open_root(&srv.dir)` (as Add Folder does), with a comment saying why.
- new `wait_watched(app, id, fs, what, cond)`: the `wait` loop (15 s, 10 ms ticks) whose timeout
  panics with `watched <watched_git_paths()>`, `the place's folders <ws.on(id)>`,
  `open on the helper <fs.roots()>` and `warnings <warnings(app)>`. Used for the watch waits of
  both C-2 tests (3 in the follow test, 2 in the replaced-folder test). git_tests.rs `wait` is
  not mine (not in the task's files) and stays as is.

Why it passes now (by reading): the root `srv.dir` is in the same `RemoteFs` the place's watch
set locates through, so `root_of(<srv>/.git/worktrees/wt)` picks root `srv` (longest prefix),
`watch_dir` sends the WatchSet and returns Ok, `flat_watches` gets `.git/worktrees/wt` and
`.git`, `tree_watches` gets `.git/refs`; the main repo's own entry (found by the `srv`
discovery) also watches `<srv>/.git` and `<srv>/.git/refs` (refcounted in the hub), so both
asserted paths are in `watched_git_paths()`. No warning is pushed (no watch failed). Removal:
`set_roots([wt])` with `before=[wt, srv]`: the `srv` entry goes (`drop_unused_repos` unwatches
it), the worktree entry's three paths are not `watchable` any more -> stale -> unwatched and
removed (`release` still locates them, `srv` stays open on that fs) -> `watched_git_paths()` is
empty. Warnings: none contain "cannot watch" / "open remote folder".

Sibling `remote_git_watch_held_through_a_replaced_folder_moves_to_its_parent`: passed at GATE3
(gate3/test.log:2954 `... ok`). It already opened every folder on the place's own `fs`; this
round only swaps its two watch waits from `wait` to `wait_watched` with the same conditions
(`&fs` is its `Arc<RemoteFs>`, deref to `&RemoteFs`), so its behaviour and oracles are unchanged.

## Files changed
- crates/vr-ide/src/remote/forget.rs (collapsible_if)
- crates/vr-ide/src/remote_git_tests.rs (C-2 test setup, live_place, wait_watched)
- rustfmt --edition 2024 on both: rc=0. Test files are skipped by the place audit
  (place_audit_tests.rs `is_test_file`), so the new `ws.on(id)` needs no own-place marker.

## Tests for the gate
- remote_git_tests::remote_git_worktree_git_dirs_follow_the_places_folders: the worktree's git
  dirs are watched once the main repo's folder joins the place, and unwatched when it leaves.
- remote_git_tests::remote_git_watch_held_through_a_replaced_folder_moves_to_its_parent:
  unchanged oracles, keeps passing.
- clippy -D warnings on forget.rs: the collapsed if.

## Check
`$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` in .claude/worktrees/g3g (log
qa-artifacts/G3G/check.log):
```
    Checking vr-ide v0.1.0 (/home/rainy/DEV/vr-ide/.claude/worktrees/g3g/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 35.12s
rc=0
```
0 warnings, 0 errors. Nothing left running (the one background check ended, rc=0).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no stage/commit/stash/checkout/restore/reset run; `git diff --stat` shows the 2 files unstaged |
| BASE-24 | pass | no merge conflict; nothing staged |
| BASE-37 | pass | the gate's exact failure (git_tests.rs:175 timeout, forget.rs:258 clippy) traced to file:line above; the fixed test drives the product's own path (folder opened on the place's file system, as `add_server_root`) |
| COST-8 | pass | edits with Edit/Write only, no heredocs; throwaway output in qa-artifacts/G3G/ |
| USER-20 | pass | one queued `cargo check --workspace --all-targets` through run-heavy.sh; no cargo test, no clippy; causes found by reading; timeout message now self-describing (`wait_watched`) |
