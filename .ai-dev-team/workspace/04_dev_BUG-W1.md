# BUG-W1 LOCAL parent-repo git watch is checked against the SSH place
Worktree: .claude/worktrees/bugw1 (branch team/bugw1 from team/batch 05ec449). Mode: bug. Side: be.

## Progress
- read: brief, WALK1 report section, located error text at crates/vr-remote/src/fs.rs:59
- root cause found: not LOCAL's watch; the SSH place's git watching its server parent repo (walk server folder lies inside /home/rainy/DEV/vr-ide on the same machine)
- code: crates/vr-ide/src/git.rs watch_repo + watchable; i18n git.parent_not_watched (en, vi); test remote_git_parent_repo_above_the_server_folder_gives_no_watch_warning
- rustfmt --check on changed .rs files: clean
- cargo check (run-heavy, one queued run): exit 0, 0 warnings, 0 errors

## Root cause (the reporter's guess was wrong)
LOCAL's watch is not routed through or checked against the SSH place. LOCAL's git (`App.git`, `server: None`) uses `vr_core::Watcher` directly (crates/vr-ide/src/git.rs:1209-1211 `None => Watcher::new(tx)`), and that watcher never produces "is not inside an open remote folder".

The notice comes from the **SSH place's own git**. In WALK1 the server folder was `qa-artifacts/walk1/sshd/home/srvproj`, which on the (same-machine) server lies inside the repo `/home/rainy/DEV/vr-ide`. The place's git found that parent repo through the helper (status bar: `parent repo: ~/DEV/vr-ide`), and `watch_repo` (old crates/vr-ide/src/git.rs:1255-1279) asked the place's watch set to watch `/home/rainy/DEV/vr-ide/.git` (flat) and `.git/refs` (tree). The place's watches go through `RemoteWatchSet::add` (crates/vr-remote/src/watch.rs:467-471) -> `item_of` -> `Shared::locate`/`root_of` (crates/vr-remote/src/fs.rs:313-325): the wire item `WatchItem { root, rel, mode }` (crates/vr-proto/src/msg.rs:207) can only name a path below an open root, so both fail synchronously with `FsFailure::NotInRoot` ("… is not inside an open remote folder", fs.rs:59). `watch_repo` turned each failure into a sticky `git.watch_failed` warning, hence "git: cannot watch /home/rainy/DEV/vr-ide/.git: … (+1 more)". The path looked like LOCAL's repo only because the walk's sshd ran on this machine inside the same repo. Any real server folder opened below its repo's top hits the same.

## Fix
crates/vr-ide/src/git.rs (only `watch_repo` and a new helper; no `// place:` marker added, removed or moved):
- `watchable(git, p)` (git.rs:1268): LOCAL's git takes any path; a server git only paths below one of its place's folders (`git.roots`, the place's `ws.paths()`, which are the helper's real root paths, the same prefix test `RemoteFs::root_of` uses).
- `watch_repo` (git.rs:1272): git dirs and `refs` that the place's watches cannot name are not asked; when any is skipped, one Info notice `git.parent_not_watched` (no server text in it, SEC-R10 untouched); a watcher is not made when nothing is left to watch. Watch failures of reachable paths still give the `git.watch_failed` warning as before.
- i18n: `git.parent_not_watched` in crates/vr-ide/src/i18n/en.toml and vi.toml.
- test accessor `GitState::watched_git_paths` (cfg(test)).

Decision taken by code (default, leader may veto): Info notice rather than silence, so the user still learns branch and marks refresh after edits only for that repo. Alternative: no notice at all (status bar already says "parent repo"). Extending the protocol so the helper may watch a repo's `.git` outside the opened folders is a contract and SEC-R11 change and was not done.

## Tests for the gate
- `remote_git_tests::remote_git_parent_repo_above_the_server_folder_gives_no_watch_warning` (crates/vr-ide/src/remote_git_tests.rs:416): LOCAL on `<local repo>/lsub` (parent .git), SSH place added beside it (in-process helper, live) on `<srv repo>/ssub` (parent .git on the server), LOCAL stays active. Asserts: no warning containing "cannot watch" / "open remote folder"; one Info `git.parent_not_watched`; the place's git holds no `.git` watch; LOCAL's git holds watches on `<local repo>/.git` and `<local repo>/.git/refs` (LOCAL watch armed).
  Why it fails on the old code (by reading): old `watch_repo` asks the place's `PlaceGitWatch` for `<srv repo>/.git` and `.git/refs`; `RemoteWatchSet::add` -> `item_of` -> `root_of` finds no open root above them -> `WatchError::Path(.., NotInRoot)` whose Display is "cannot watch <p>: <p> is not inside an open remote folder", pushed as two `git.watch_failed` warnings in the same tick the place's branch arrives -> the first assertion fails (the Info assertion fails too: the key does not exist).
- Related existing tests the gate should run with it: `remote_git_tests::remote_git_branch_and_ahead_behind_come_from_the_server_and_follow_its_git_folder` (an SSH place whose `.git` is inside its folder is still watched through the helper), `remote_git_parent_repo_label_uses_the_server_home_not_the_local_one`, `git_scopes_to_active_place`, `remote_git_watcher_refuses_another_places_file_system`, `place_audit_tests::*` (marker counts unchanged: git.rs guarded 9, local-state 2, own-place 4), the i18n catalogue tests (new key in both languages).

## Commands run
- `rustfmt --edition 2024 --check crates/vr-ide/src/git.rs crates/vr-ide/src/remote_git_tests.rs` -> rc=0
- `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (CARGO_TARGET_DIR=qa-artifacts/gate1/target) ->
  ```
      Checking vr-ide v0.1.0 (/home/rainy/DEV/vr-ide/.claude/worktrees/bugw1/crates/vr-ide)
      Finished `dev` profile [unoptimized + debuginfo] target(s) in 33.08s
  [exited with code 0]
  ```
  0 `warning`/`error` lines. No cargo test run (USER-20).

## Files changed
- crates/vr-ide/src/git.rs
- crates/vr-ide/src/i18n/en.toml
- crates/vr-ide/src/i18n/vi.toml
- crates/vr-ide/src/remote_git_tests.rs

## Out-of-scope issues noticed
- A place whose folder `repo/sub` is later replaced by `repo` (nested replace) keeps the repo entry made while `.git` was out of reach, so it stays unwatched until the place reconnects (watch_repo runs only when a repo entry is made). Rare; not fixed here.
- The live replay of the reporter's steps (BASE-37) was not run: no binary rebuild in this task (USER-20); the gate's run of the test above plus a WALK1 re-walk on the next build are the proof.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| a place fixture with an SSH place beside LOCAL | remote_git_tests.rs helpers | reused `window`, `add_place`, `server_exec`, `place_git`, `warnings`, `git_tests::{Fixture, wait}` |
| "is this path reachable on the wire" | vr-remote `Shared::root_of` (pub(crate), not reachable from vr-ide) | mirrored its prefix test over `GitState::roots` in `watchable` |
| notice plumbing | `GitState::infos` / `blame_infos` | reused |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | nothing staged, committed, stashed or reset; `git diff --stat` in the worktree shows 4 unstaged files |
| BASE-24 | pass | no merge in this task; leader stages and commits |
| BASE-37 | pass | reporter's steps rebuilt as the test (LOCAL folder in a parent repo, SSH place connected, LOCAL active, notice checked after connect); live replay not-run (no rebuild allowed, USER-20), noted above |
| COST-8 | pass | every file change through Edit/Write; no heredocs |
| USER-20 | pass | USER-20 "plugin 1.0.51 batch mode applies — each task may run ONE queued compile check" (amended rule): one queued check through run-heavy.sh, exit 0; no cargo test; reproduction is a gate test with the failing-by-reading reason above |

## Place rules (brief)
- LOCAL's watch stays LOCAL: pass. `watchable` is true for every path when `git.server` is None (git.rs:1268), so LOCAL's git watches as before; the test asserts LOCAL's `.git` and `.git/refs` watches are armed.
- A server place's checks never apply to LOCAL paths: pass. The roots check applies only to a git with `server: Some` (a server place's git).
- place_audit markers stay accurate: pass. The two `// place: guarded` lines in watch_repo stay directly above their `watch_dir` / `watch` calls; no marker added or removed; MARKED rows for git.rs (guarded 9, local-state 2, own-place 4) unchanged.

## Quick pass 1
On top of 640bafd, same worktree. Leader findings:
1. [minor] Info expires (INFO_NOTICE_TTL 5 s) before a slow branch: fixed. In crates/vr-ide/src/remote_git_tests.rs, `remote_git_parent_repo_above_the_server_folder_gives_no_watch_warning` now first waits for the Info notice (`wait(.., "the parent-repo info", ..)`, Info level and the `git.parent_not_watched` text). Then it waits for the place's branch, ticks once and asserts there is no watch warning. The other assertions are unchanged.
2. [minor] "lies above the server folder" is wrong for a sibling linked worktree: fixed. en.toml now says "git: the repo's .git is outside the server folder and is not watched; branch and marks refresh after edits only". vi.toml now says "git: .git của kho nằm ngoài thư mục máy chủ nên không được theo dõi; nhánh và dấu chỉ cập nhật sau khi sửa". The test reads the text through `app.t("git.parent_not_watched")`, so it follows the new wording with no literal to update.

Commands:
- `rustfmt --edition 2024 --check crates/vr-ide/src/remote_git_tests.rs` -> rc=0
- `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (one queued run, shared gate1 target) ->
  ```
      Checking vr-ide v0.1.0 (/home/rainy/DEV/vr-ide/.claude/worktrees/bugw1/crates/vr-ide)
      Finished `dev` profile [unoptimized + debuginfo] target(s) in 30.77s
  [exited with code 0]
  ```
  0 warning/error lines; no cargo test (USER-20).

Files changed in this pass: crates/vr-ide/src/remote_git_tests.rs, crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/vi.toml (git diff --stat: 3 files, 9 insertions, 9 deletions, unstaged).
Rule rows touched: COST-8 pass (Edit only), USER-20 pass (one queued check, no test), BASE-11 pass (nothing staged or committed).
