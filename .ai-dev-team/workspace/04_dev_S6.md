# S6 Git per place (App.git for LOCAL + GitState per SSH place; marks/blame keyed by place; git views scope to the active place)
Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/s6 (branch team/s6 at 4b59144), target dir target-s6.

## Progress
- read brief, plan ssh-ws §1/§3/§5/§6, S2 notes, places.rs, git.rs, remote_git_tests.rs, git_tests.rs helpers, place_audit_tests MARKED/MARKERS, callers of `app.git` / `crate::git::` outside the row
- design chosen (B5-neutral): App.git keeps serving the window's place (LOCAL, or the old remote window's SSH place via sync_place/reset_place as before); every other SSH place gets its own GitState in SshWorkspace.git, bound by code in tick (sync_places) when live; views route by the document's/active place. Callers outside the row (editor_view, app.rs, app_workspace.rs, explorer.rs) keep working unchanged on master; At-keyed API added for S10a (integration points below)
- wrote tests first in remote_git_tests.rs (`git_scopes_to_active_place`, `remote_git_place_without_a_link_runs_no_git_on_this_disk`) — they need the new API (compile-red), runtime red shown by mutations later
- code in git.rs: GitState.place, ServerGit.fs = PlaceFs + PlaceGitWatch adapter, sync_place via places.fs(window), sync_places, git_of/git_of_mut/with_git/git_places, per-git tick (tick_git), At-keyed API (shown_marks_at, marks_for_at, branch_at, forget_doc_at, on_fs_event_at), guard in discover/git_watcher/watch_unborn for an unbound SSH-place git; place_audit_tests MARKED git.rs: fenced 4 → 0 (row removed), guarded 2 → 9
- started first build (qa-artifacts/S6/build1.log): compiled clean, exit=0
- related run 1 (qa-artifacts/S6/related1.log): all green (below)
- red proofs m1+m2, m3 (below), each restored by cp and `cmp` identical
- guard run 1 (guard1.log): fmt diff in remote_git_tests.rs (mine), clippy `unused mut` git.rs:757 (non-test cfg) → fixed with `carry_test_exec`, rustfmt on my three files only; guard run 2 (guard2.log) green
- capabilities.md: S6 row added
- final rerun on the final code (final.log): empty_workspace_tests, remote_lifecycle disconnect test, tests/remote_guard

## Files changed (worktree team/s6, nothing staged)
- crates/vr-ide/src/git.rs
  - `GitState.place` (+ `place()`): the place a git serves. `App.git` = LOCAL, or the old remote window's place after `sync_place` (unchanged behaviour, B5); an SSH place's git gets its id when bound.
  - `ServerGit.fs` is the place's `PlaceFs` (was `Arc<dyn WorkspaceFs>` = `app.fs()`); `.git` watches go through `PlaceGitWatch` (a `WatchSet` over the place's `PlaceWatch`, so only that place's paths, SEC-S1).
  - `sync_place` (old window) binds `App.git` from `app.remote()` + `places.fs(window_place())`; `server_git(remote, fs, test_exec)` shared with `sync_places`.
  - `sync_places` (new, each tick, decided by code): each SSH place except the old window's: live and unbound → bound to `Live.remote`/`Live.fs`, started, settings copied from `App.git` (`settings_of`); bound and not live → its git replaced by a fresh one (everything shut down); bound → roots follow `ws.paths()` when they differ. The place going drops its `SshWorkspace` and so its git (`Drop` → `shutdown`).
  - Routing: `git_of`/`git_of_mut`/`with_git` (take the state out for the call, put it back), `git_places`; `tick` → `tick_git(app, git, now)` per place; `drain_discovered`, `drain_git_events`, `drain_responses`, `schedule`, `schedule_annotations`, `cancel_unneeded_file_blames`, `set_inline`, `blame_infos`, `root_git_changed` now take the `GitState`. `schedule`/`schedule_annotations`/`sync_annotations` only act on a document whose `View.place` is the git's place; `drain_responses` counts a file as open only as a tab of that place (SEC-S2).
  - Views: `status_label` shows `shown_place` (active place; the old remote window's place while it runs, B5) — the active doc's root when the doc is of that place, else the place's active/first root; `inline_text`, `current_file_blame` (blame column), `sync_annotations` use the active document's place.
  - At-keyed API: `shown_marks_at`, `marks_for_at`, `branch_at`, `forget_doc_at`, `on_fs_event_at`; `on_fs_event` routes to `App.git`'s place (the app watcher's).
  - Guards (SEC-S1): `discover` starts no discovery for a git of an SSH place without a server binding; `git_watcher` makes no local `Watcher` for it; `watch_unborn` never stats for it.
  - `toggle_annotations` sets every place's git; `shutdown` shuts every place's git down.
  - Markers: the 4 `fenced` lines → `guarded` (watches through the git's own place's watcher; discovery guarded as above); 3 new `guarded` lines in `PlaceGitWatch`.
  - cfg(test): `server_binding` now compares places (window place == `App.git`'s binding), `place_bound(app, id)`, `discovery_starts(place, root)`.
- crates/vr-ide/src/remote_git_tests.rs: module doc names the AC test; `Ends` exec wrapper, `add_place`, `open_in_place`; tests `git_scopes_to_active_place`, `remote_git_place_without_a_link_runs_no_git_on_this_disk`. Existing tests unchanged.
- crates/vr-ide/src/place_audit_tests.rs: own lines only — `("git.rs", "fenced", 4)` removed, `("git.rs", "guarded", 2)` → 9.
- git_tests.rs: unchanged (no change needed; its suite is in the related run).

## Tests added
- `remote_git_tests::git_scopes_to_active_place` (AC-S2, SEC-S2): LOCAL repo on `main` + an SSH place (testkit helper, spy exec) on another repo on `on-server`. The place's git is bound by code and finds its repo through its helper; LOCAL's git holds only the local repo; `branch_at(LOCAL, server folder)` is None. With the server doc active: `active_place()` = the place, status = `on-server`, an edit gives one mark under `At(place, path)` and none under `At(LOCAL, path)`, LOCAL's git is asked nothing; the blame column comes from the place's git. Back on the LOCAL tab: `main`. Removing the place shuts its git down (exec `shutdown` counted) and nothing is shown for it.
- `remote_git_tests::remote_git_place_without_a_link_runs_no_git_on_this_disk` (SEC-S1): a disconnected place whose folder is a real local repo (decoy): not bound, no branch, 0 helper runs, LOCAL's git did not take the folder; `discovery_starts(LOCAL)` true, `discovery_starts(ssh id)` false.

## Commands run + result (CARGO_TARGET_DIR=target-s6, all through run-heavy.sh)
- `cargo test -p vr-ide --lib --no-run` → `Finished test profile ... in 4m 02s`, exit=0
- related run 1 (qa-artifacts/S6/related.sh → related1.log):
  - `--lib git_tests` → `ok. 38 passed; 0 failed`
  - `--lib remote_git_tests` → `ok. 12 passed; 0 failed`
  - `--lib blame_column_tests` → `ok. 16 passed; 0 failed`
  - `--lib place` (place_tests, place_audit_tests, places) → `ok. 153 passed; 0 failed`
  - `--lib empty_workspace_tests` → `ok. 23 passed; 0 failed`
  - `--lib remote_lifecycle_tests::remote_lifecycle_disconnect_resets_git` → `ok. 1 passed`
  - `--test remote_guard` → `ok. 11 passed; 0 failed; finished in 166.93s` (file unchanged, B5)
- red proofs (BASE-51; copies `qa-artifacts/S6/git.rs.m12.pre-mutation`, `git.rs.m3.pre-mutation`; restored by `cp`, `cmp` → `restored-identical` both times):
  - m1 `git_of` returns `App.git` for every place → `git_scopes_to_active_place ... FAILED` (`timed out waiting for the place's repo`)
  - m2 `discover` guard off (`&& false`) → `remote_git_place_without_a_link_runs_no_git_on_this_disk ... FAILED` at remote_git_tests.rs:741 (`!discovery_starts(id, ..)`)
  - m3 `git_places` skips every SSH place (tick never runs their gits) → `git_scopes_to_active_place ... FAILED` (`timed out waiting for the place's repo`)
- guard, exactly as written (guard2.log, final code):
  - `cargo fmt --all --check` → no output, `fmt exit=0`
  - `cargo clippy --workspace --all-targets -- -D warnings` → `Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 16.18s`, `clippy exit=0`
  - same run, final code: `git_tests` 38 passed, `remote_git_tests` 12 passed, `blame_column_tests` 16 passed, `place` 153 passed; 0 failed each
- final rerun on the final code (final.log): `--lib empty_workspace_tests` → `ok. 23 passed; 0 failed`; `--lib remote_lifecycle_tests::remote_lifecycle_disconnect_resets_git` → `ok. 1 passed`; `--test remote_guard` → `ok. 11 passed; 0 failed; finished in 138.39s`
- nothing left running; target-s6 kept (D125; free disk 32 GB > 20 GB)

## Deviations from the plan (with reason)
1. B5 layering: until S10a, `App.git` keeps serving the old single-place remote window's place (bound by `sync_place`, reset by `reset_place`, both kept), so every existing caller outside the row (`app.git.shown_marks`, `app.git.branch_of_root`, `app.git.forget_doc` in app.rs / app_workspace.rs / ui/editor_view.rs / commands/explorer.rs) keeps exactly today's behaviour on master. `SshWorkspace.git` of the old window's place stays unbound; every other SSH place (only tests until S10a's `add_ssh`) gets its own bound git. S10a deletes `sync_place`/`reset_place` and the old window, and then `App.git` is LOCAL only — the routing (`git_of`) needs no change for that.
2. "Bound at add" is done by code each tick (`sync_places`) rather than by a call in `add_ssh` (S10a's file): a place added by any path is bound on the next tick, and re-rooted when its folders change, without the caller having to remember (CLAUDE.md: code decides).
3. A place that loses its link (Disconnected) has its git dropped and bound again when live; S10b may refine this when it owns reconnect.
4. The AC test sits in remote_git_tests.rs (needs its helper server); its plan name lacks the `remote_git_` prefix, so the module doc names the exception.
5. No i18n change; the one new error text ("no server binding", watcher of an unbound SSH-place git) is unreachable in practice because `discover` already refuses before a watch is asked; it follows the existing untranslated `e.to_string()` of the local arm.

## Integration points (not my files; for S10a, not needed for B5 on master)
- crates/vr-ide/src/ui/editor_view.rs:326 `.and_then(|p| app.git.shown_marks(p))` → `.and_then(|p| crate::git::shown_marks_at(app, &vr_core::place::At::new(app.views[active].place, p)))` (the drawn doc's `View.place`).
- crates/vr-ide/src/app.rs:999 (`add_doc`) `self.git.forget_doc(&path);` → `crate::git::forget_doc_at(self, &At::new(place, path.clone()));`; app.rs:1098 (`close_doc`) the same with the closed view's place.
- crates/vr-ide/src/commands/explorer.rs:1535-1536 (S3's file) `app.git.forget_doc(old/new)` → `crate::git::forget_doc_at(app, &At::new(place, ...))` with the moved row's place.
- crates/vr-ide/src/app.rs:1468 and app_workspace.rs:736 `self.git.branch_of_root(&r.path)` → `crate::git::branch_at(self, &r.at())` once `App.workspace` roots carry the LOCAL place and the old window is gone (today its roots are tagged LOCAL while `App.git` serves the window's place, so keep the current call until S10a).
- app.rs:2069 `crate::git::on_fs_event(self, &ev)`: with S10a's per-place receivers, call `crate::git::on_fs_event_at(self, place, &ev)` per receiver.
- S10a `places::add_ssh`: nothing to call — `sync_places` binds the place's git on the next tick from `Live.remote`/`Live.fs` and `ws.paths()`.

## i18n keys
- none

## New states
- `GitState.place`: LOCAL by default; set by `sync_place` (old window) or `sync_places` (bind). Reset only with the whole state. Quit: `shutdown(app)` shuts every place's git down. Place removed: the state drops with `SshWorkspace` (Drop → shutdown). Link lost: state replaced (old one shut down). A second bind cannot happen while bound (`bound` check). A hung server git: the existing exec shutdown / discovery kill paths apply per state; `with_git` puts the state back or drops it when the place went during the call.
- `with_git` leaves a default `GitState` in the slot during the call (no workers; its drop is a no-op shutdown).

## Out-of-scope issues noticed
- `app.display_path(path)` (used in blame notices) names a server path of a non-window SSH place relative to `App.workspace`; harmless today (no such places before S10a), S10a/S4 may want a place-aware display.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| place types, place-checked fs and watch | capabilities.md (S1, S2), vr-fs place.rs | reused `At`, `PlaceId`, `PlaceFs::watcher` → `PlaceWatch` (adapter only to the `WatchSet` git already uses) |
| SSH place state, live link | places.rs (S2) | reused `Places::{all, ssh, ssh_mut, fs, ids, window}`, `SshWorkspace.{git, ws, live()}`, `App::{active_place, window_place}` |
| server git exec / binding | git.rs `sync_place`, `ServerGit` | extended: `server_git()` shared by the old window and SSH places |
| test server, spy exec, fixtures | remote_git_tests `window`, `server_exec`, `Spy`; git_tests `Fixture`, `wait` | reused; added `Ends` (counts exec shutdown) and `add_place`/`open_in_place` |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status --short`: only git.rs, remote_git_tests.rs (row) + own MARKED row in place_audit_tests.rs (allowed by brief); app.rs/editor_view/explorer.rs untouched, listed as integration points |
| BASE-2 | pass | plan §1 keyed-by-At, §3 rows git.rs:544/:569/:575, §5 SEC-S1/S2 followed; layering deviations 1–5 with reasons |
| BASE-3 | pass | tests written before the code (progress line 3); runtime red by m1/m2/m3 |
| BASE-4 | pass | real output pasted above (related1.log, guard2.log, final.log) |
| BASE-5 | pass | every build/test through run-heavy.sh (logs show slot waits) |
| BASE-6 | pass | code, comments, notes in English |
| BASE-7 / BASE-24 | pass | nothing staged or committed (`git status --short` shows ` M` only) |
| BASE-9 | pass | SEC-S1 guards: unbound SSH-place git never discovers/watches/stats locally (`discover`, `git_watcher`, `watch_unborn`); watches through the place's `PlaceWatch` |
| BASE-10 | pass | related set only: git_tests, remote_git_tests, blame_column_tests, place*, empty_workspace_tests, the lifecycle disconnect test, tests/remote_guard; no full suite |
| BASE-11 | pass | worked only in worktree s6; team files only in main-tree $TEAM_WS |
| BASE-14 | pass | long runs as background tasks, turn ended, no polling/sleep |
| BASE-15 | pass | only own background tasks; no kill/pkill used |
| BASE-16 | pass | `## Reuse` table; capabilities.md S6 row added |
| BASE-18 | pass | no sub-agents started |
| BASE-19 | pass | notes created before first change; progress lines per step |
| BASE-20 | pass | nothing removed except `WorkspaceFs` import (unused after the change, compile/clippy clean); `sync_place`/`reset_place` kept (B5) |
| BASE-22 | pass | new tests `remote_git_` prefixed; AC test keeps the plan's name, exception stated in the module doc |
| BASE-23 | pass | both git entry paths tested: old-window App.git (12 existing remote_git_tests) and per-place git (2 new tests) |
| BASE-25 | pass | `cargo fmt --all --check` exit 0; `cargo clippy --workspace --all-targets -- -D warnings` → `Finished ... in 16.18s` exit 0 |
| BASE-38 | pass | rustfmt only on git.rs, remote_git_tests.rs, place_audit_tests.rs |
| BASE-46 | pass | guard2.log + final.log ran on the final code |
| BASE-51 | pass | m1+m2 and m3 from copies in qa-artifacts/S6/, restored with cp, `cmp` → restored-identical |
| BASE-54 | pass | CARGO_TARGET_DIR=target-s6 for every build |
| COST-1 | pass | heavy commands via run-heavy.sh |
| COST-3 | pass | no polling of background output |
| COST-4 | pass | no full suite run |
| COST-8 | pass | source edits with the Edit tool (one empty `cat >>` heredoc early on appended nothing; no other shell edits); rustfmt per BASE-38 |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set includes tests naming git (`grep crate::git::` callers: blame_column_tests, empty_workspace_tests, remote_lifecycle_tests) |
| COST-13 | pass | scripts in qa-artifacts/S6/ (related.sh, guard.sh, final.sh) |
| COST-16 | pass | test output filtered to result/failure lines |
| COST-22 | pass | target-s6 kept by brief (D125), free disk 32 GB |
| USER-13 | pass | binding, unbinding and re-rooting of each place's git decided by code each tick (`sync_places`); views pick the place by `active_place()`/`View.place` |
| AC-S2 | pass | `remote_git_tests::git_scopes_to_active_place` ok; red by m1, m3 |
| SEC-S1 | pass | `remote_git_place_without_a_link_runs_no_git_on_this_disk` ok (red by m2); `PlaceGitWatch` takes only its place's paths; tests/remote_guard 11 passed |
| SEC-S2 | pass | `git_scopes_to_active_place`: marks under `At(place, p)` only, none under `At(LOCAL, p)`; LOCAL git asked nothing; `drain_responses` open-check per place |
| B5 | pass | remote_guard, place_tests, existing 12 remote_git_tests and the lifecycle disconnect test unchanged and green; old window still uses App.git via sync_place/reset_place |
| n-a | n-a | BASE-8 (no deps), BASE-12/13/17 (no other repos, shared env or toolchain changes), BASE-21 (no secrets), BASE-26..45, 47..50, 52, 53 (no rewrite parity, data, browser, containers, schema, credentials or UI in this task); COST-2/5/6/7/11/12/14/15/17..21 (no e2e, CI, goldens, images or audits) |

## Quick pass 1
Brief: review_S6.md minors 1–5 + QC's 2 proposed tests. Worktree s6, CARGO_TARGET_DIR=target-s6.
### Progress
- 1. read review_S6, QC tests, git.rs (sync_places, reset_place, settings_of, git_watcher, view-place helpers); copies `qa-artifacts/S6/qp/git.rs.pre-qp`, `remote_git_tests.rs.pre-qp`
- 2. tests first (3 new for findings 1/2/4 + test-only `git::watcher_made`), QC's 2 tests adopted; red run `qa-artifacts/S6/qp/red.log` (script red.sh)
- 3. fixes in git.rs; rustfmt on git.rs + remote_git_tests.rs; guard + related `qa-artifacts/S6/qp/check.log` (check.sh)
- 4. one unrelated failure in the `place` filter (ai_team_tests, matched by name) rerun once: `qa-artifacts/S6/qp/rerun.log`

### Files changed (this pass)
- crates/vr-ide/src/git.rs — `ServerGit.remote` + `same_link`; `sync_places` rebinds a place whose live link is not the binding's; `git_watcher` refuses a file system of another place; `reset_place` uses `settings_of` + `carry_test_exec`; `served_place` (old-window LOCAL view → window place) used by `active_doc_place`, `active_doc_in`, `open_in`, `sync_annotations`; test-only `watcher_made`
- crates/vr-ide/src/remote_git_tests.rs — 3 new tests + QC's 2 tests (with `Remap`)

### Per finding
1. fixed — `sync_places`: `bound` requires the binding's `Remote` to be the place's live one (`same_link`: `ptr::eq` of the `HostInfo` inside the one shared `Arc<Inner>` per connection; the binding holds a clone so no address reuse; no new vr-remote API). Otherwise the bind arm runs and the old state drops (shutdown). Test `remote_git_place_rebinds_when_its_link_is_replaced` (Live swapped between ticks with a second helper; new exec used, old exec shut down, no more runs on the old link). Red: "timed out waiting for the repo through the new link".
2. fixed — `git_watcher`: `Some(s) if s.fs.place() != git.place => Err("place mismatch")`; `PlaceGitWatch` doc names the check. Test `remote_git_watcher_refuses_another_places_file_system` (control: own place's fs makes a watcher). Red: panicked at remote_git_tests.rs:879 (the refusal assert).
3. fixed — `reset_place` builds its state with `settings_of(&old)` + `carry_test_exec`; one source. Pure refactor, no new test: covered by `remote_lifecycle_disconnect_resets_git` and the remote_git tests (green in check.log). No red possible for a no-behaviour change.
4. fixed — `served_place`: in the old remote window a view tagged LOCAL counts as the window's place (no LOCAL git exists there). Deviation from the brief's wording: S4's `doc_place` limits this to a LOCAL tab *without a file*, but the review's case is a LOCAL tab *with* a server path after Save As, which that rule would not cover; every document of the old window was served by `App.git` before S6, so mapping every LOCAL view restores exact B5. Test `remote_git_local_tagged_tab_in_the_old_window_is_the_window_place` (inline blame, branch, gutter mark after an edit). Red: "timed out waiting for inline blame".
5. fixed — this pass's red runs kept: `qa-artifacts/S6/qp/red.log`.
- QC tests adopted without `#[ignore]` as `remote_git_same_path_two_places_follow_their_own_place` and `remote_git_unlinked_place_runs_no_git_in_the_decoy`: `qc_` dropped and the module's `remote_git_` prefix added (module doc rule, BASE-22). Both pass before and after the fixes (they test existing behaviour).

### Commands + output (trimmed)
red.log (before fixes):
```
remote_git_place_rebinds_when_its_link_is_replaced ... FAILED — timed out waiting for the repo through the new link
remote_git_watcher_refuses_another_places_file_system ... FAILED — panicked at remote_git_tests.rs:879:5
remote_git_local_tagged_tab_in_the_old_window_is_the_window_place ... FAILED — timed out waiting for inline blame
remote_git_same_path_two_places_follow_their_own_place ... ok
remote_git_unlinked_place_runs_no_git_in_the_decoy ... ok
```
check.log (final code):
```
cargo fmt --all --check → fmt exit=0
cargo clippy --workspace --all-targets -- -D warnings → Finished `dev` profile ... in 8.00s, clippy exit=0
git_tests 43 passed; remote_git_tests 17 passed; blame_column_tests 16 passed; empty_workspace_tests 23 passed;
remote_lifecycle_disconnect_resets_git 1 passed; --test remote_guard 11 passed (159.87s)
place: 157 passed; 1 failed — ai_team_tests::a_late_restart_answer_never_replaces_a_running_team_run (ai_team_tests.rs:113, matched by the name filter, not a git/place file)
```
not mine: crates/vr-ide/src/ai_team_tests.rs — `a_late_restart_answer_never_replaces_a_running_team_run` panicked at :113 "the team start never answered" (10s wait) twice while both heavy slots were busy (rerun.log). On the pre-pass code (copies swapped in, restored, `cmp` → restored-identical): ok in 0.23s (ai_team_pre.log); on the final code again: ok in 0.15s (ai_team_post.log). A load-dependent flake, not caused by this pass; worth adding to the known-flake list.
- `git diff | grep -nE '\|\| true|&& false'` → empty (exit 1); `git status --short`: ` M` git.rs, place_audit_tests.rs, remote_git_tests.rs only; nothing staged.
- nothing left running (all background runs completed; no servers/watchers started).

### New states (quick pass 1)
- `ServerGit.remote`: a clone of the link the binding was made on. Kept only while bound; dropped with the state. A replaced link → the old state is dropped (exec shutdown, discoveries and watches end) and a new one is bound in the same tick; a second replacement is the same path. A place that goes Disconnected → existing `(true, None)` arm. No new thread or wait.

### Rule compliance (quick pass 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only git.rs and remote_git_tests.rs changed this pass (`git status --short`) |
| BASE-2 | pass | review_S6 fixes as stated; finding 4 deviation explained above (review's case has a file) |
| BASE-3 | pass | 3 tests written first, red in qp/red.log for the stated reasons |
| BASE-4 | pass | real output above (red.log, check.log, rerun.log, ai_team_pre/post.log) |
| BASE-5 | pass | every build/test through run-heavy.sh |
| BASE-6 | pass | code, comments, notes in English |
| BASE-7 / BASE-24 | pass | nothing staged or committed |
| BASE-9 | pass | SEC-S1 check now made by code in `git_watcher`; rebind on link change |
| BASE-10 | pass | related set only (git_tests, remote_git_tests, blame_column_tests, place, empty_workspace_tests, lifecycle disconnect test, tests/remote_guard) |
| BASE-11 | pass | worktree s6; team files under $TEAM_WS |
| BASE-14 | pass | long runs in background, turn ended, no polling |
| BASE-15 | pass | only own runs; no kill |
| BASE-16 | pass | finding 3: one source (`settings_of` + `carry_test_exec`); reused `Ends`, `Spy`, `add_place`, `remote_single`, testkit |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | progress lines 1–4 above |
| BASE-20 | pass | removed only the duplicated carry-over lines in `reset_place` |
| BASE-22 | pass | new tests `remote_git_` prefixed (QC tests renamed to the module convention) |
| BASE-23 | pass | old-window path (`remote_git_local_tagged_tab_...`) and per-place path (`remote_git_place_rebinds_...`) both tested |
| BASE-25 | pass | `cargo fmt --all --check` exit 0; `cargo clippy --workspace --all-targets -- -D warnings` Finished, exit 0 (check.log) |
| BASE-38 | pass | rustfmt only on git.rs and remote_git_tests.rs |
| BASE-46 | pass | check.log ran on the final code; ai_team_post.log on the final code |
| BASE-51 | pass | pre-pass copies qp/*.pre-qp; the pre-pass swap was restored from qp/*.post-qp, `cmp` → restored-identical |
| BASE-54 | pass | CARGO_TARGET_DIR=target-s6 |
| COST-1 | pass | run-heavy.sh |
| COST-3 | pass | no polling |
| COST-4 | pass | no full suite |
| COST-8 | pass | source edits with Edit only; rustfmt per BASE-38 |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set includes the git callers' tests (blame_column, empty_workspace, lifecycle) |
| COST-13 | pass | scripts qp/red.sh, qp/check.sh |
| COST-16 | pass | output filtered to result lines |
| USER-13 | pass | rebinding a place's git when its live link changes is decided by code each tick (`sync_places` + `same_link`); the place check of the watcher is code (`git_watcher`); the old window's LOCAL-tagged view is mapped by code (`served_place`); nothing left to the model or the user |
| AC-S2 | pass | `git_scopes_to_active_place`, `remote_git_same_path_two_places_follow_their_own_place` ok |
| SEC-S1 | pass | `remote_git_watcher_refuses_another_places_file_system` (red before), `remote_git_unlinked_place_runs_no_git_in_the_decoy`, `remote_git_place_without_a_link_runs_no_git_on_this_disk` ok; remote_guard 11 passed |
| SEC-S2 | pass | `remote_git_same_path_two_places_follow_their_own_place` (same path, marks per place) ok |
| B5 | pass | `remote_git_local_tagged_tab_in_the_old_window_is_the_window_place` (red before); existing remote_git, lifecycle and remote_guard tests green |
| n-a | n-a | as in the main table (no deps, data, UI, CI, containers, secrets, toolchain changes) |

## Merge check
Head 2853895, target dir target-s6. Logs in /tmp/claude-1000/-home-rainy-DEV-vr-ide/0aecf216-8f84-47af-b695-15eda5ba90da/scratchpad.
- fmt --check: pass (fmt.log)
- clippy -D warnings: pass (clippy.log)
- guard script (profile: fmt + clippy): pass
- test -p vr-ide --lib: 2 failures under load (lib.log): ai::team::tests::team_cleanup_gives_up_a_hung_scan_and_frees_the_lock, ai_away_tests::a_refusal_never_writes_on_and_a_busy_lock_waits_for_a_later_tick. Both known flakes; both pass alone (alone.log, 2 passed); S6 diff touches no team/away files.
- test -p vr-ide --test remote_guard: 11 passed (rg.log)
Verdict: MERGE_OK
