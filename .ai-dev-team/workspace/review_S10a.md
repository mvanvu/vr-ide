# Review S10a (core-1): CHANGES_REQUESTED

Scope: `git -C .claude/worktrees/s10a diff team/ssh-ws...team/s10a` (commit 4b3a3a4). Static review only; no tests run.

## Findings

### [major] crates/vr-ide/src/places.rs:423-425: the active place ignores the explorer's SSH sections (SEC-S3, plan §1 table)
`active_place()` still maps `Focus::Explorer => Some(self.window_place())`, and the comment still says "S3 adds a section per place". The plan table says "Explorer | the cursor row's section". In production `window_place()` is always LOCAL now, so `place_allows` (which S10a routes through `active_place()`) never sees an SSH place while the explorer has the keys.
Scenario: connect `bob@h`, focus the explorer and put the cursor on a row of `SSH: bob@h`. Then:
- `terminal.new` starts a local shell (`new_tab_place` → LOCAL) instead of a server shell;
- a project search scopes the local folders (`scope_place` → `active_place`);
- every `LocalOnly` command runs (LOCAL_FOLDER, RECENT_WORKSPACES, AI_ACCOUNTS, team…), so SEC-S3's "refused while an SSH place is active" does not hold for explorer focus;
- `sync_mode` → `note_active_place` sets `places.last = LOCAL`, so the next no-document focus also reads LOCAL.

No server path reaches a local API (the explorer file commands refuse rows of other places through `on_other_place`, and paths are typed), so the security impact is low. It is still a contract mismatch on the guard this row switches on, and question 2 of the brief.
Fix: `Focus::Explorer => Some(self.explorer.cursor_place())` (it falls back to `explorer.place`, which is the window's own place, so the old window keeps its behaviour), and fix the comment. Add a `place_tests` case: cursor on a section row gives `active_place() == id` and refuses `LOCAL_FOLDER`; cursor on a local row gives LOCAL and allows it.

### [major] crates/vr-ide/src/remote/mod.rs:168-174: "live" never ends, so a dropped place blocks every reconnect to its target
`live_place_of` refuses a connect when `s.is_live()`, which reads `SshState::Live`. In S10a production nothing moves a place out of `Live`:
- the place's `Live.life` events are never read (`lifecycle::tick` reads only `remote_ui.life`, which is now always `None`);
- the section's x and Reconnect go to `close_place_asking` / `reconnect_place`, which refuse with `rleave.not_remote` unless the place is the old window.

Scenario: connect `bob@h`, then the network drops. Either the supervisor gives up (`Failed(GaveUp)`) or ssh needs a password again (`LoginNeeded`; the login tab is never reopened). Nothing is shown. `/remote bob@h` says "already connected to bob@h", and the section x says "not remote". The target stays unusable until the window closes. The `events()` receiver also grows unread for the life of the window (it is unbounded).
Fix (small, decided by code): count a place as connected only while its link can still serve, e.g. `s.live().is_some_and(|l| !matches!(l.remote.state(), LinkState::Failed(_) | LinkState::Closed | LinkState::LoginNeeded))`. Add a wiring test that sets the place's fake link to `Failed(GaveUp)`, sends a second `/remote bob@h` and checks that it starts. Alternatively the leader records that S10b (per-place tick, `reconnect_of`) must land before any build of `team/ssh-ws` is used. The branch is not installed, but the refusal that S10a adds is what makes the state a dead end.

### [minor] crates/vr-ide/src/remote/mod.rs:762-785: the failure path of `add_place` leaks the login and the helper
`life_of` starts the supervisor before `add_ssh`. On `None`, the `NewSsh` is dropped: the supervisor halts through its `Drop`, but the hidden login tab is dropped instead of being closed and reaped (`close_login` used to do this) and `h.remote` is never shut down. It cannot happen today (`PlaceFs::remote` refuses only LOCAL or a non-remote file system), so this is minor.
Fix: build the `PlaceFs` before starting the life, or have `add_ssh` hand back the `NewSsh` on failure so the caller can call `close_login` / `remote.shutdown`.

## Answers to the brief
1. **Typed layer.** Verified: `ServerFs::new` refuses LOCAL and non-remote file systems, `At::local` exists only for LOCAL, and `LocalPath` has a private field. Each case:
   - explorer section file commands, paste, move and delete refuse other places (`on_other_place`, `targets_elsewhere`), and open is refused (`explorer.other_place_open`);
   - the local watcher only touches the window tree;
   - git per place goes through `server_git`;
   - terminals: `add_tab` uses `local_tab_dir` (LOCAL roots only) or `server_tab_dir`, and the session keeps no remote tab (`kept_terminals`);
   - drag and drop: none in the explorer, and a terminal paste is text;
   - `workspace_of` / `add_checked` do no disk I/O.

   I found no server path that reaches a local API, and no local path that reaches a server's file system. The remaining gap is planned: no runtime sweep of a mixed window until S13a, and `remote_guard` still sweeps only the old window (SEC-S9 blocks the master merge).
2. **Focus cases.** Terminal, AI, the editor with a server document and welcome (`last`) are correct. The explorer is wrong (first finding).
3. **Connect flow.** `add_ssh` matches plan §2 steps 1, 2, 3 and 5; the watcher is in S10a2. The second-connect refusal runs before anything starts, but see the second finding. `end_places` stops the supervisor and shuts down the helper (bounded), moves the login tab to the panel before `terminal::shutdown` reaps it, and runs `-O exit` per link; the order in `event_loop.rs` is right. No supervisor leaks on the success path.
4. **Search check order.** It is the same conjunction and both checks have no side effect other than one notice. Correct.
5. **Terminal Enter branch.** Dead in production (`is_remote()` is always false there), and the tab is LOCAL, so `place_allows` allows it. Correct until S10a2.
6. **Test changes.**
   - `into_old_window`, `kept_tabs` and the `remote_world` rewrite are sound as transition harnesses. As a result, the production connect → drop/login path has no lifecycle test until S10b (ties to the second finding).
   - The 10 s wait still catches a disconnect that never ends the helper: the test holds its own `Remote` clone, the fake `close` only counts, so the link reaches `Closed` only through `shutdown` or the helper exiting. The failure now just takes 10 s. `wait_no_process_in` also covers the kept SSH tab's shell, which runs in `server_proj`.
   - Arming in the harness is the same as the old integration-binary behaviour, and `become_local` disarms.
7. **Old window.** `become_remote(` is called only from `*_tests.rs` and `tests/remote_guard.rs`; `Place::Remote` and `map_window_place` are reached only through it, and nothing in production arms the fence.
8. **USER-13, i18n and B5.**
   - USER-13: the active place, the refusal and the close sequence are decided by code.
   - i18n: no new keys; `rleave.retry_connected` is in both en and vi.
   - B5: without SSH places every source gives LOCAL and `allowed_at(LocalOnly, LOCAL)` is true, so behaviour is unchanged for local-only users.

## Rule check S10a
| Rule | Result | Evidence |
|---|---|---|
| SEC-S3 | fail | explorer focus reads LOCAL (first finding); other focus cases pass (`place_allows_follows_the_active_place`) |
| SEC-S7 | pass | `same_target_twice_refused`; one live place per target (dead-end state: second finding) |
| SEC-S2 | pass | search.rs check order; server results never replaced |
| SEC-R8 / SEC-S1 (typed paths) | pass | answer 1 |
| SEC-R20 / SEC-R24 | pass | `end_places`; `closes == 1` after shutdown |
| SEC-R16/R17 | pass | supervisor only with the connect's own connector |
| SEC-S9 | n-o | S13a sweep; master merge blocker kept |
| USER-13 | pass | answer 8 |
| B5 | pass | answer 8 |
| i18n | pass | no new keys |
| BASE-19 (notes, rule compliance) | pass | 04_dev_S10a.md |

## Files read
- crates/vr-ide/src/app_workspace.rs: read
- crates/vr-ide/src/commands/search.rs: read
- crates/vr-ide/src/commands/terminal.rs: read
- crates/vr-ide/src/place.rs: read
- crates/vr-ide/src/place_tests.rs: read
- crates/vr-ide/src/places.rs: read
- crates/vr-ide/src/remote/lifecycle.rs: read
- crates/vr-ide/src/remote/mod.rs: read
- crates/vr-ide/src/remote_connect_wiring_tests.rs: read
- crates/vr-ide/src/remote_connect_ws_tests.rs: read
- crates/vr-ide/src/remote_lifecycle_tests.rs: read
- crates/vr-ide/tests/remote_guard.rs: read

---

# Round 2 (fix round 1, efcaa5c against 4b3a3a4): APPROVED

## Earlier findings
- **[major] Explorer focus reads LOCAL: closed.** `places.rs:432-438` maps an SSH section row (or its header) to its place, and a row of the window's own tree (or no row) to `window_place()`.
  - The departure from my one-liner is right. In the old window, `explorer.place` stays LOCAL when `explorer::attach` has not run, so my claim that `cursor_place()` falls back to the window's own place did not hold. The developer's `place_active_place_of_remote_tabs_in_the_old_window` failure shows it.
  - Section places are never `explorer.place`: `sync_places` skips the window's own place. So the match cannot send a section row to `window_place()`.
  - Covered by `place_explorer_cursor_row_decides_the_active_place`, which checks `active_place`, `places.last`, `new_tab_place`, `scope_place`, the `LOCAL_FOLDER` refusal and the header row. The red proof is recorded.
- **[major] A dropped place blocks reconnects to its target: closed.**
  - `link_serves` excludes `Failed(_)`, `Closed` and `LoginNeeded`, and keeps `Connected`, `Stalled` and `Reconnecting`, the states the supervisor can still recover from by itself. That is the right split.
  - Excluding `LoginNeeded` is needed: the supervisor only polls `master_alive` there, and with vr-ide's own per-connect socket (a random dir per plan) that master never comes back.
  - The refusal still holds while a place is serving (`same_target_twice_refused`).
  - Tests: `a_closed_place_…` and `a_failed_place_…` (real `Supervisor` with `NeverBack`/`NoWait` reaching `GaveUp`), with red proofs.
- **[minor] The failure path of `add_place` leaks the login and the helper: closed.**
  - `add_ssh` now returns `Result<PlaceId, Box<NewSsh>>`. The `PlaceFs` is built first, and the place is inserted as `Disconnected` and given the connection only afterwards, so every refusal before that hands the whole `NewSsh` back.
  - `add_place` puts the login tab back into `remote_ui.login_tab`, and `close_login` hangs it up and reaps it (`close_later`). A worker then stops the supervisor, runs `remote.shutdown(true)` and `backend.close(link)`.
  - The worker is unbounded, but it runs while the window is alive and the path cannot be reached. Acceptable.

## Newly added code
- **`drain_places`** is called every `App::tick` through `remote::tick` → `lifecycle::tick`. Each `events()` call is its own subscription channel, so discarding the place's events affects no other reader (the supervisor and git subscribe separately). The unbounded growth is gone, and the test asserts `queued() == 0`. Per-place notices remain S10b's.
- **`link_serves`** is a pure, code-decided predicate (USER-13 holds).

## Notes for S10b (not findings)
- `LoginNeeded` has no test of its own; it goes through the same predicate as the two tested states.
- With the user's own ControlPath (shared master), a place in `LoginNeeded` can come back after a second connect to the same target has already added a new place, which leaves two serving places on that target. There is no `-O exit` on the user's master (m1), so neither place ends the other. S10b's `reconnect_of` should reuse the dropped place instead of adding a second one.

## Rule check S10a (round 2)
| Rule | Result | Evidence |
|---|---|---|
| SEC-S3 | pass | explorer focus follows the cursor section; `place_explorer_cursor_row_decides_the_active_place` (red proof 1) |
| SEC-S7 | pass | `same_target_twice_refused`; a dropped place no longer blocks (red proof 2) |
| SEC-R20 / SEC-R24 | pass | the failure path ends the login, supervisor, helper and master |
| USER-13 | pass | liveness decided from the link state by code |
| BASE-19 | pass | "## Fix round 1" in 04_dev_S10a.md |

## Files read (round 2)
- crates/vr-ide/src/places.rs: read
- crates/vr-ide/src/remote/mod.rs: read
- crates/vr-ide/src/remote/lifecycle.rs: read
- crates/vr-ide/src/commands/search.rs: read (visibility only)
- crates/vr-ide/src/place_tests.rs: read
- crates/vr-ide/src/remote_connect_wiring_tests.rs: read
