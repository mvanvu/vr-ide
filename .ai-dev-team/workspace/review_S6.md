# Review S6 — Git per place (code + security)

Verdict: **APPROVED** (no blocker/major; 5 minor). Security: **SECURE** for SEC-S1/S2 within the B5 scope.

Tools available: Read, Bash (read-only git/grep), Write (this file only), Skill, SendMessage, SubagentHandback.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/git.rs | read (whole diff, plus `shutdown`, `reset_place`, `spawn_discovery`, `set_roots`, blame column readers) |
| crates/vr-ide/src/remote_git_tests.rs | read (diff) |
| crates/vr-ide/src/place_audit_tests.rs | read (diff) |
| target-s6/ (untracked) | skipped — build output |

Contracts followed: places.rs (`fs`, `live`, `window`, `map_window_place`), place.rs (`become_remote`/`become_local`), app.rs `add_doc`, vr-fs `PlaceWatch`, master 03061b9 `commands/file.rs::doc_place` and `place_jobs.rs` save-as.

## Findings

[minor] git.rs:753 (`sync_places`) — a link swapped while staying live keeps the old binding
Scenario: S10b reconnect replaces `SshState::Live(A)` with `Live(B)` between two ticks, so no tick sees `Disconnected`. `bound && live` is the `_ => {}` arm, so the git keeps A's exec and fs. Every git request for that place then fails and the status, marks and blame for the place stay empty until the next disconnect. This cannot happen on master because no reconnect exists yet (deviation 3).
Fix: keep the link identity in `ServerGit` (for example `Arc::ptr_eq` of the place fs, or a `Live` generation) and rebind in code when it changes. Do this before or inside S10b.

[minor] git.rs:87 / git.rs:1228 — the place check inside `PlaceGitWatch` can never trigger, so the `guarded` claim is enforced by construction only
Scenario: `PlaceGitWatch::at` tags every path with the watch's own place, so `PlaceWatch`'s check against other places never fails. SEC-S1 depends only on `server.fs` being the git's own place fs. Today that holds in both binders, but no code checks it.
Fix: in `git_watcher`, refuse (`Err`) when `s.fs.place() != git.place`. Optionally add the same check in `server_git`'s callers. The marker comment then describes a check the code actually makes.

[minor] git.rs:789 (`settings_of`) — duplicates the carry-over block of `reset_place` (git.rs:629-638) (BASE-16)
Fix: `reset_place` builds its state with `settings_of(&old)` + `carry_test_exec`.

[minor] git.rs:898-912 (`active_doc_place` / `active_doc_in` / `open_in`) — small B5 change in the old remote window for tabs tagged LOCAL
Scenario: in the old remote window, a `/keys` or AI-diff tab has `View.place` LOCAL. After a Save As onto a server folder, it has a server path but keeps LOCAL: master 03061b9 `place_jobs` never retags the view. `status_label` then shows the active root's branch instead of the root of that file. Before S6 it showed the file's root. Marks are unaffected: the tab is `read_only`, which `schedule` skipped before S6 as well.
Fix: in the old window (`window_place()` not local), treat a LOCAL view as the window's place, which mirrors S4's `doc_place`. Out of scope, for the leader to send to S4/S10a: on master a server Save As does not retag `View.place`, so S4's `doc_place` sends the next plain save of such a tab to LOCAL (uncertain: the fence may refuse that write).

[minor] evidence — the m1–m3 red runs left no log
The notes quote the failure lines, and the pre-mutation copies exist in `$TEAM_WS/qa-artifacts/S6/`. No log with the `FAILED` output was kept. By reasoning, each mutation makes the stated test fail. m2's quoted line 741 is the line number before rustfmt.

## S10a integration points (judged)
- The list is complete against `grep app.git. / crate::git::` outside git.rs. The blame column (`blame_width`, `blame_labels`), `inline_text`, `status_label` and `sync_annotations` are already routed inside git.rs. `annotations_on` reads `App.git`, and that stays correct because `toggle_annotations` sets every place's git.
- `ui/editor_view.rs:326` `app.git.shown_marks(p)` is the remaining SEC-S2 gap once S10a adds places beside LOCAL. With two tabs on the same path, the SSH tab would draw LOCAL's marks. S10a must switch it to `shown_marks_at` and add a test that checks the gutter as drawn. The current test checks `shown_marks_at` only.
- `open_in_place` (test) goes through `add_doc`, which watches through `watcher_of(window_place())`. That is not git's concern, but S10a must route it too.

## Conflict risk with master (03061b9, S4)
None textual: S4 touches neither git.rs, nor any caller of `app.git`, nor `place_audit_tests.rs`. The one semantic interaction is the minor finding above on git.rs:898-912.

## Per-tick cost / UI thread
`sync_places` costs O(SSH places) per tick: Arc clones, one `ws.paths()` Vec, and a slice compare. `set_roots` runs only on a change. `with_git` allocates one default `GitState` per place per tick (channel and empty maps) and drops it, which is cheap. The change adds no blocking I/O on the UI thread: discovery runs on its own thread, `remote.info()` is cached, and the `PlaceWatch` calls are the same as before (`fs.watcher`).

## Rule check S6
| Rule | Result | Evidence |
|---|---|---|
| SEC-S1 | pass | `discover` git.rs:982 returns NoRepo for a non-LOCAL git without `server`; `git_watcher` errs for it; `watch_unborn` never stats for it; a bound git gets its exec from `server_git` (`spawn_discovery` sets `opts.exec`) and its watches from its own place's `PlaceFs`. `remote_git_place_without_a_link_runs_no_git_on_this_disk` checks `runs == 0`, LOCAL repo count 1, `discovery_starts(id)` false. Hardening: minor 2 |
| SEC-S2 | pass | one `GitState` per place; `git_of`/`shown_marks_at`/`branch_at` key by `At.place`; `schedule`/`schedule_annotations`/`drain_responses` act only on docs whose `View.place == git.place`; the test asserts no marks under `At(LOCAL, p)` and LOCAL `requests_sent` unchanged. Gutter drawing deferred to S10a (above) |
| B5 | pass | `App.git` keeps the old window via `sync_place` (binds from `places.fs(window)`, which `map_window_place` always sets Live before `is_remote`) and `reset_place`; views in the old window are retagged to the window place (`become_remote`); no caller outside git.rs changed; existing 12 remote_git, remote_guard 11, lifecycle tests green in final.log. Cosmetic edge: minor 4 |
| USER-13 | pass | binding, unbinding and re-rooting decided by code each tick (`sync_places`); view place from `active_place()`/`View.place`. Reconnect identity: minor 1 |
| sync_places cost | pass | see section above |
| place_audit MARKED | pass | `grep -c "place: guarded" git.rs` = 9 = MARKED row; the 4 former `fenced` sites are now reachable only by a bound git (server watcher/exec) or by LOCAL's git; wording caveat: minor 2 |
| BASE-51 | pass | pre-mutation copies `git.rs.m12/.m3.pre-mutation` present; failure lines quoted in notes; mutations plausibly red by reading the code; no failure log kept (minor 5) |
| No test weakened | pass | `git diff` vs HEAD (4b59144) on tests: only additions in remote_git_tests.rs plus the MARKED row. The `diff master -- '*tests*'` deltas in remote_file_tests.rs and the deleted snapshot are S4's newer master content, not S6 removals |
| `\|\| true` / `&& false` | pass | `git diff \| grep -nE` empty (exit 1) |
| BASE-16 | pass (minor 3) | reuse table present; `settings_of` duplicates `reset_place` carry-over |
| BASE-4 / BASE-25 | pass | related1.log, guard2.log (fmt/clippy exit 0), final.log contain the quoted results |
