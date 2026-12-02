# Review S10b — SSH lifecycle per place (code + security)

Verdict: **CHANGES_REQUESTED** · runtime: pending gate (batch mode, nothing run; judged by reading)
Diff: `team/s10b` c5978ea..438946b (one commit). Reviewer tools: Read, Bash (read-only git/grep), Write (this file), Skill.

## Findings

[major] crates/vr-ide/src/remote/mod.rs:1006-1018 — SEC-S4: the place's login ssh is hung up before its helper shutdown and `-O exit`
Scenario: `end_place_later` starts the worker (supervisor stop → `remote.shutdown(true)` → `close_now`) and then calls `login.close_later()` right away on the UI thread. That drop sends SIGHUP to the login at once. With vr-ide's own master (`ControlPersist=no`), the login ssh *is* the master, so the helper's Shutdown goes out on a master that is already dying. The place's server terminals and AI agents then keep running until the helper's drop grace runs out (60 s, D19), not "at once", even though the user closed the place. The tests use the in-process fake (no master), so they cannot see this.
Fix: move `login.into_terminal()` into `Ending` and drop it on the worker after `close_now`. Add a test where the fake Backend records the order (stop, shutdown, close) and the login pid is still alive when `closes` increments.

[major] crates/vr-ide/src/remote/lifecycle.rs:819-823, remote/mod.rs:1006-1022 and :1043 — closing a place blocks the UI thread on server calls
Scenario: `close_doc` → `watcher_of(place).unwatch` and the drop of `ws.watch` / `ws.git` (in `end_place_later` and `retire_link`) both run on the UI thread. Each one ends in `RemoteWatchSet::release(tell=true)`, which makes a synchronous `WatchSet` call bounded by CALL_DEADLINE = 10 s (vr-remote watch.rs:517-521, fs.rs:47). The user closes a place whose link is Stalled ("not answering"), with 3 tabs and 2 folders open: the window freezes for up to about 50 s. On a healthy link it costs one round trip per watched path.
Fix: take the place out first (`places.remove`) so that `close_doc` finds no watcher. Put `watch` and `git` into `Ending` and drop them on the worker after `remote.shutdown`: on a closed session those calls fail at once.

[major] crates/vr-ide/src/commands/terminal.rs:1731-1737 (with :1162 and remote/mod.rs:633) — Enter on an ended re-login tab starts a local shell that is still marked as the place's login
Scenario: the re-login ssh exits (wrong password, ctrl+c) and the user presses Enter on the ended tab. `restart` → `replace_term` runs a LOCAL shell but keeps `login_of = Some(id)` and `connect_login`. As a result:
- `reopen_login` sees a running re-login tab and returns `Not`, so the place's login never opens again.
- On a later Reconnecting, `hide_login` hides that local shell as the place's `login_tab`.
- The quit counts skip it.
Fix: in the ended-tab Enter branch, a tab with `login_of = Some(id)` closes and calls `remote::reopen_login(app, id)`, never `restart`. Add a test for it.

[major] crates/vr-ide/src/remote_lifecycle_tests.rs — changed behaviour without a test
None of these is tested:
- (a) `disconnect_place` ends the place's AI sessions, its folder picker and its pending AI add, while another place's stay.
- (b) The closed place's `pending_login` entry goes and another place's entry stays.
- (c) Bounded close: a Backend whose `close` hangs (or a supervisor whose stop hangs) leaves `close_place_asking` returning at once, and `shutdown` finishes within the bound. The old "window close bound" case was never rebuilt.
- (d) Save all with a server save still Pending closes the place once the save lands (`leave_when_saved` with `Leave::Place`).
Fix: one test each. Tie each fake to `Tied` as the existing tests do.

[minor] crates/vr-ide/src/commands/terminal.rs:1740 (`close_active`, :1210) — an ended SSH tab closes without its place
Scenario: the user has a `file.close` chord that `[terminal]` does not bind (VS Code style ctrl+F4) and uses it on an exited `SSH:` tab. Only the tab goes: the place stays live with no SSH tab. This contradicts `close_tab_asking` ("running or exited").
Fix: `close_active` calls `close_tab_asking`.

[minor] crates/vr-ide/src/remote/lifecycle.rs:814-850 — closing a place while a connect to its target runs brings back a new place
Scenario: the user presses Enter on a disconnected place, which starts a refill connect (Stage::Login is not modal). The user then clicks the section x and the place is removed. Once the password is typed, `place_of_target` (mod.rs:815) finds nothing and `add_ssh` creates a new place.
Fix: `disconnect_place` aborts the connect or handover whose target is the place's (`remote::abort`).

[minor] crates/vr-ide/src/remote/lifecycle.rs:497-511, 855 — USER-13: Retry on a given-up place tells the user to disconnect and connect again
Scenario: a place's link is Closed, or failed with Protocol or Version. Enter on its header (now shown disconnected) says "disconnect and connect again". `retry_none` still says "this window". Yet code already has the refill path (`place_of_target` + `retire_link`) that could run that connect itself and keep the place's tabs.
Fix: `reconnect_place` starts the refill connect for those states. DifferentServer and DifferentFolder keep their question.

## Files read
crates/vr-ide/src/commands/{app,dialog,explorer,remote,terminal}.rs — read · crates/vr-ide/src/explorer_tests.rs — read · crates/vr-ide/src/i18n/{en,vi}.toml — read · crates/vr-ide/src/remote/lifecycle.rs — read (whole file) · crates/vr-ide/src/remote/mod.rs — read · crates/vr-ide/src/remote_connect_wiring_tests.rs — read · crates/vr-ide/src/remote_lifecycle_tests.rs — read (whole file). Followed: vr-remote ssh/control.rs (close, owned), watch.rs (release), remote.rs (shutdown), places.rs (refill_ssh), app.rs (close_doc, keep_discarded), terminal.rs (restart, replace_term, close_active).

## Rule check S10b
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | row files plus declared deviations (explorer.rs filter, mod.rs reopen/refill, dialog/remote docs) |
| BASE-2 | pass | internal APIs only; `DialogAction::RemoteNotSame(PlaceId)`; callers updated (check exit 0) |
| BASE-3 | n-o | batch mode; red/green waits for the gate. By reading, each of the 12 new cases fails on c5978ea (stub close, drained events, no `pending_login`, `offline_place_of` skipped a Live LoginNeeded place) |
| BASE-6 | pass | English comments, no bug history |
| BASE-7 | pass | commit 438946b is imperative with no AI trailer |
| BASE-9 | pass | names come only from `ai::remote::host` (validated target) and `sanitize` (SEC-S8); `doc_name` never shows a server path as a local one |
| BASE-16 | pass | reuses the fake Backend, testkit, `sync_places`, `ControlMaster::close` |
| BASE-20 | pass | grep: no use left of `rleave.close_later`, `rlife.the_server`, `remote_ui.link/life`, `offline_place_of` or `end_server` |
| BASE-22 | pass | the plan's test names are used as written |
| BASE-38 | n-o | fmt is in the gate |
| COST-38 | pass | one `cargo check` via run-heavy in its own target; no tests run |
| COST-39 | pass | `Tied`/`TiedApp` drop guards run `remote::shutdown` + `term::shutdown`; stand-ins are `sleep 30`; the shim exits; in-process servers; waits bounded at 10 s |
| USER-4 | pass | no real ssh; the shim and the fake live in temp dirs |
| USER-13 | fail (minor) | Retry on a Closed or final-failure place leaves the reconnect to the user (finding 7). Done in code: login queued behind a connect, one place per target, refusal when several places are open |
| USER-20 | pass | no build or test by the reviewer |
| SEC-S4 | fail | finding 1: helper Shutdown and `-O exit` race the login hang-up |
| SEC-S7 | pass | `place_of_target` + `retire_link`: one place per target; each link's `-O exit` goes only to its own random socket (`ControlMaster::plan`) |
| m1 (user ControlPath) | pass | `ControlMaster::close` returns at once when `socket` is None; `user_controlpath_no_o_exit` asserts an empty shim log |
| m3 (login queue) | pass | `reopen_login` returns Queued while a connect runs; `open_queued_logins` opens it only if the place still waits for a login; `reopen_login_queued_behind_connect` |

## Re-check (fix round 1, 438946b..ca5193b, D200)

Verdict: **APPROVED** · runtime: pending gate (nothing run, judged by reading)

| # | Finding | Status | Evidence |
|---|---|---|---|
| 1 | SEC-S4: login hung up before helper shutdown and `-O exit` | fixed | `Ending.login` is dropped on the worker after `remote.shutdown` → watch/git drop → `close_now` (mod.rs `end_later`). `close_hangs_up_the_login_after_the_helper_and_the_master` checks at the counted close that the login is alive and the helper is Closed. The red on 438946b is timing-dependent (it depends on how fast the hang-up thread reaps the login); the green is deterministic. |
| 2 | Watches dropped on the UI thread | fixed | `disconnect_place` removes the place first, so `close_doc` finds no watcher. `end_place_later` moves `watch`/`git` to the worker, after shutdown; a place with no connection uses `drop_later`. `retire_link` moves `watch` (keeping `git` is explained in the notes). `closing_a_place_on_a_hung_link_does_not_hold_the_window`. `end_places` at window close goes to S13a (leader). |
| 3 | Ended re-login tab + Enter started a local shell | fixed | terminal.rs: a tab with `login_of` closes and calls `reopen_login`, never `restart`. `enter_on_an_ended_login_tab_opens_the_place_login_again` checks the new pid's cmdline. |
| 4 | Tests (a)–(d) missing | fixed | 4 tests, plus a real gap fixed (`ai.pending_add` of the closed place). (b), (c) and (d) pass on 438946b because they cover behaviour 438946b already had. They fail on c5978ea, the base of the task, so they count as the missing tests: acceptable. The `Stuck` connector and the hung close hook end within 30 s and are released before the asserts (COST-39). |
| 5 | `close_active` skipped the place close | fixed | now calls `close_tab_asking`. No test of its own: it is one line, it is reachable only with a `file.close` chord that `[terminal]` does not bind, and `close_tab_asking` is already tested. Acceptable for a minor. |
| 6 | Close during a connect to the same target brought the place back | fixed | `disconnect_place` aborts the connect or the handover (and its `RemoteConnect` picker) of the same target. `closing_a_place_ends_a_connect_to_its_target`. |
| 7 | USER-13: Retry left the reconnect to the user | fixed | `reconnect_place` decides: Closed, a failure that cannot be retried, or no supervisor → `refill` (a new connect into the same place, `rleave.connecting_again`); DifferentServer/Folder → asks again; otherwise `retry_place`. `retry_place` ↔ `reconnect_place` cannot loop: the retryable+supervised branch does not hand back. `retry_none`/`retry_final` were removed with no use left. `retry_on_a_closed_link_connects_again_into_the_same_place`. |

New, not blocking:

[minor] crates/vr-ide/src/commands/terminal.rs:1733-1737 — Enter on an ended re-login tab opens a login even when the place no longer waits for one
Scenario: the re-login tab ended, then the link came back (Reconnected; `hide_login` moves only running tabs, so the ended tab stays). Enter → `reopen_login` opens a new `ssh … -N` labelled "SSH login: bob@h", which stays in the panel for a place that is Connected. The same happens on a Failed link.
Fix: open only when `remote.state() == LoginNeeded`, as `open_queued_logins` already checks; otherwise just close the tab.

Rule check changes: SEC-S4 → pass; USER-13 → pass. Other rows unchanged.
