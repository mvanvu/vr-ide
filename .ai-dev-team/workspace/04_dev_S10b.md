# S10b SSH workspace per-place lifecycle
Mode: implement · side fe+core (vr-ide) · worktree .claude/worktrees/s10b (team/s10b from team/ssh-ws c5978ea) · build mode batch (USER-20: one compile check, no tests)
unverified: no test was run (batch mode); every `pass` row below that rests on a test waits for the batch gate. The tree compiles (check below).

## Progress
- read: plan row S10b and leader notes; D184, D190–D193
- leader D194: check uses CARGO_TARGET_DIR=qa-artifacts/S10b/target
- design: per-place Life events in lifecycle::tick (notices by target, login reopen per place queued behind a connect, FilesChanged per place, give-up keeps the Remote and the section shows disconnected via sync_places); close_place_asking/disconnect_place per place (worker: supervisor stop, remote.shutdown, backend.close (owned master only does -O exit), login close); SSH tab close hook; remote.disconnect/retry on the command's place; refill reuses any place of the target (retiring a dropped link); quit names unsaved files per place
- [code] remote/mod.rs, lifecycle.rs, terminal.rs (close hook, login_of), dialog.rs, remote.rs docs, explorer.rs sync_places given-up, app.rs quit names, i18n en/vi (closed, pick_place; close_later, the_server removed), explorer_tests + wiring test adjusted
- [tests] remote_lifecycle_tests rewritten/added (12 new cases + harness)
- [check] cargo check --workspace --all-targets: exit 0, no error or warning (below)
- [notes] final notes, rule table checked

## Files changed (repo-relative, worktree .claude/worktrees/s10b)
- crates/vr-ide/src/remote/lifecycle.rs — rewritten per place: `tick` = drain every place's events → `apply(app, id, ev)`, open queued logins, leave when saved; notices per place (`said` per place, target in text); `link_given_up`; `close_pickers_of`; `ask_not_same(id)`; `command_place` (active SSH place, else the only one, else `rleave.pick_place`); `enum Leave { Quit, Place(id) }`; `doc_name(app, i, with_place)`; per-leave counts/ask/answer; `close_place_asking`; `disconnect_place` (closes the place's docs, terminals incl. SshMain and its relogin tab, AI sessions, pickers, pending login, leaving; forgets section watches; removes the place; ends it in a worker; `explorer::sync_places`; `git::roots_changed`; info `rleave.closed`). Old copy kept at qa-artifacts/S10b/lifecycle.orig.rs.
- crates/vr-ide/src/remote/mod.rs — `RemoteUi` lost the window `link`/`life`; gained `pending_login: Vec<PlaceId>` and `closing: Vec<Receiver<()>>`; `link_serves` pub(crate); connect login detection skips relogin tabs (`login_of`); `relogin_index`; `enum Reopen { Opened, Queued, Not }` + `reopen_login(app, id)` (queued while a connect runs; one running relogin tab per place); `hide_login`; `place_of_target` (any place of the target; refill calls `retire_link` first so one target never has two live places — reconnect_of reuse); `Ending`/`ending_of`/`end_later`/`end_place_later` (bounded supervisor stop, bounded remote shutdown, `close_now` = backend close: `-O exit` only for an owned master); `retire_link`; `wait_closing` at shutdown so a close worker is never cut off; `#[cfg(test)] wait_closed`.
- crates/vr-ide/src/commands/terminal.rs — `login_of: Option<PlaceId>` on TermTab (None in the 3 constructors); `close_tab_asking` on an SshMain(place) tab → `lifecycle::close_place_asking` (closing an SSH tab disconnects that place only). Quit's terminal question unchanged (already counts every place's remote terminals).
- crates/vr-ide/src/commands/app.rs — quit's unsaved list names each file as `target: relative/path` via `lifecycle::doc_name(app, i, true)`.
- crates/vr-ide/src/commands/dialog.rs — `DialogAction::RemoteNotSame(PlaceId)`; Close → `close_place_asking(app, place)`.
- crates/vr-ide/src/commands/remote.rs — docs of remote.disconnect / remote.retry (act on the command's place).
- crates/vr-ide/src/commands/explorer.rs — deviation: `sync_places` gives a given-up place (Failed/Closed) no fs/remote, so its section shows disconnected and Enter retries. One filter line; needed for "every lifecycle path calls sync_places" to show the give-up.
- crates/vr-ide/i18n/en.toml, vi.toml — added `rleave.closed`, `rleave.pick_place`; removed `rleave.close_later`, `rlife.the_server` (unused now).
- crates/vr-ide/src/remote_lifecycle_tests.rs — rewritten (old copy qa-artifacts/S10b/remote_lifecycle_tests.orig.rs): drop-guard harness + 12 new cases; kept deleted-on-server wording, kept notices, busy counts, config check.
- crates/vr-ide/src/explorer_tests.rs — `section_header_x_closes_and_enter_reconnects_its_place`: the x now really closes the place (place and section gone, notice `rleave.closed`); click order changed so the x comes last.
- crates/vr-ide/src/remote_connect_wiring_tests.rs — dropped the assert on the removed `remote_ui.link`.
- ui/status_bar.rs — no change needed: the segment already reads the active place (`segment_for`); `drop_shows_only_in_own_tabs` proves it.

## Tests for the gate (each with the red it shows on the old code)
All in crates/vr-ide/src/remote_lifecycle_tests.rs unless noted. Gate command: `cargo test -p vr-ide --lib -- remote_lifecycle explorer_tests::section_header_x remote_connect_wiring i18n`.
| Test | Proves | Red on old code |
|---|---|---|
| close_ssh_tab_disconnects_place_only | closing the SshMain tab of host A removes place A, its terminals and section; place B and its tab stay live | old close only closed the tab; place A stayed Live |
| disconnect_one_of_two_hosts_leaves_other | remote.disconnect on A's place ends A (supervisor, remote, login), B keeps its link and docs | old `close_place_asking` was a stub; A stayed |
| drop_shows_only_in_own_tabs | killing A's server shows the lost segment/notice only while A's tab is active; B's tabs show live | old tick drained events without per-place notices; no lost notice at all |
| user_controlpath_no_o_exit | shim ssh logs args: owned master → `-O exit bob@h` and its socket folder removed; user ControlPath → empty log; the login pid ends | old disconnect was a stub; log empty in both cases, pid alive |
| reopen_login_queued_behind_connect | LoginNeeded while a connect runs queues the place; the login opens once the connect ends | no `pending_login`; login opened over the connect's tab (or never) |
| login_needed_opens_the_login_tab_of_its_place_once | LoginNeeded opens one relogin tab labelled for that target with `login_of = place`; a second LoginNeeded opens none | old `reopen_login` used the window link (None): no tab |
| a_dropped_place_is_filled_by_the_next_connect_of_its_target | connecting a target that has a dropped place refills it; one place per target | old code added a second place for the target |
| remote_lifecycle_disconnect_closes_the_command_place_only | remote.disconnect with LOCAL active and one SSH place closes that place; with two it refuses (`rleave.pick_place`) | old disconnect only said `close_later`; place stayed |
| remote_lifecycle_close_with_an_unsaved_server_file_asks_and_keeps_it_in_recovery | close asks Save all/Discard/Cancel; Discard keeps the server copy in recovery | old code asked nothing; no dialog |
| remote_lifecycle_quit_names_the_unsaved_files_of_every_place | quit message names `bob@h: a.txt` for each place | old message named the absolute path |
| remote_lifecycle_not_the_same_server_asks_about_its_place_only | DifferentServer on A opens `RemoteNotSame(A)`; Close ends A only | events never applied per place; `RemoteNotSame` had no id |
| remote_lifecycle_a_given_up_place_shows_disconnected_and_retries | give-up keeps docs, section shows disconnected; Enter/Retry runs `sup.retry()` | events drained silently; section stayed live |
| explorer_tests::section_header_x_closes_and_enter_reconnects_its_place (adjusted) | the x closes the place and its section | old x left the place (stub) |

Every fake process is tied to its test: `Tied(World)`/`TiedApp(App)` Drop guards run `remote::shutdown` + `terminal::shutdown`; relogin programs are `/bin/sh -c "sleep 30"` started through the fake Backend's `login_cmd` (never real ssh) and checked dead through /proc (`alive(pid)`); waits are bounded (`wait_until` 10 s) (COST-39). No dependency on team/fl13's testutil.

## Check result
`( cd .claude/worktrees/s10b && $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets )` with CARGO_TARGET_DIR=qa-artifacts/S10b/target (D194), background task, log qa-artifacts/S10b/check1.log:
```
    Checking vr-ide v0.1.0 (/home/vu-dev/DEV/vr-ide/.claude/worktrees/s10b/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 40.27s
exit 0
```
0 errors, 0 warnings; first run, no rerun.

## i18n keys
- added: `rleave.closed` ("{target}: SSH workspace closed; its terminals, AI sessions and helper ended"), `rleave.pick_place` ("SSH: several SSH workspaces are open ({targets}); focus a file, terminal or section of the one to act on"), both in en.toml and vi.toml
- removed: `rleave.close_later`, `rlife.the_server`

## Reuse
| Need | Reused | Where |
|---|---|---|
| fake server, link drop | vr-remote testkit `ServerHandle.kill()` | remote_lifecycle_tests |
| fake ssh backend with login program and close counter | remote_connect_tests fake Backend (`login_cmd`, `closes`) | remote_lifecycle_tests |
| per-place segment/notice wording, retry, root release | existing `segment_for`, `deleted_wording`, `kept_notice`, `retry_place`, `reconnect_place`, `release_place_roots` | lifecycle.rs (kept) |
| section refresh | `explorer::sync_places`, `git::roots_changed` | every lifecycle path |
| owned vs user ControlPath close | vr-remote `ControlMaster::owned()` / `SshBackend.close` | close worker |
| ask dialog | existing RemoteLeave dialog (Save all / Discard / Cancel) | close_place_asking |
New reusable piece for the index: `lifecycle::command_place` (place a remote command acts on), `lifecycle::doc_name` (`target: rel/path` label), `remote::end_place_later` (bounded place teardown off the UI thread).

## Out of scope (for later rows)
- places.rs `SshState::Disconnected` doc still says "or the reconnects gave up"; give-up now stays Live with a given-up link.
- tests/remote_guard.rs comments near line 714 (leave_place, "Until S10b…") are stale; the sweep's remote.disconnect now closes the place (S13a).
- One combined quit question (terminals + unsaved of every place) was not built: it would change 5 remote_file_tests; only the unsaved names are per place.

## Self-review
- One place per target: refill retires the old link before reuse, so a shared user ControlPath cannot leave two live places.
- Teardown off the UI thread with bounded waits; shutdown waits for pending close workers (≤ CLOSE_WAIT×4) so `-O exit` runs before exit.
- `-O exit` only for an owned master; a user ControlPath is never closed by vr-ide.
- Login reopen decided by code: queued behind a running connect, one tab per place, exited tab replaced.
- remote.disconnect with several places and LOCAL active refuses instead of guessing.
- Risk: tests not run; borrows and cfg(test) items checked by the compile check only. Red proofs wait for the batch gate.

## Commands run
- the one compile check above (exit 0). No test, build, clippy or fmt (USER-20 batch mode).
- `$TEAM_BIN/rule-checks.sh notes-table` on this file.

Nothing left running: the check background task finished; no server, watcher or process started.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to the row's files plus the listed deviations (explorer.rs filter, dialog/remote docs, 2 adjusted tests) |
| BASE-2 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-3 | n-a | red/green run waits for the batch gate (USER-20); expected red of each test listed in Tests for the gate |
| BASE-4 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-5 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-6 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-7 | n-a | no commit by this agent (leader commits) |
| BASE-8 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-9 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-10 | n-a | related tests not run (batch mode, USER-20); gate command listed |
| BASE-11 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-12 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-13 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-14 | pass | the compile check ran as a background task; turn ended, no sleep loop |
| BASE-15 | pass | nothing killed; only my own check task, finished |
| BASE-16 | pass | Reuse table: testkit, fake Backend, existing lifecycle helpers, sync_places |
| BASE-17 | pass | nothing installed or upgraded |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress lines in this file |
| BASE-20 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-21 | pass | no secret in code, logs or notes |
| BASE-22 | pass | required test names used as written; helpers follow neighbours |
| BASE-23 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-24 | pass | nothing staged |
| BASE-25 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-26 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-27 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-28 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-29 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-30 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-31 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-32 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-33 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-34 | n-a | no guard or permission denial hit |
| BASE-35 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-36 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-37 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-38 | pass | rustfmt style kept by hand (fmt not allowed in batch mode) |
| BASE-39 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-40 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-41 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-42 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-43 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-44 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-45 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-46 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-47 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-48 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-49 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-50 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-51 | n-a | no mutation run (batch mode) |
| BASE-52 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-53 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-54 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| BASE-55 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-1 | pass | the one check went through run-heavy.sh |
| COST-2 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-3 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-4 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-5 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-6 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-7 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-8 | pass | edits with Edit and perl -pi; one empty python3 heredoc invoked by mistake changed nothing and was not repeated |
| COST-9 | pass | nothing left running |
| COST-10 | pass | gate list limited to the related tests |
| COST-11 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-12 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-13 | pass | backups and log only in qa-artifacts/S10b/ |
| COST-14 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-15 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-16 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-17 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-18 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-19 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-20 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-21 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-22 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-23 | pass | one progress line per step group |
| COST-24 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-25 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-26 | pass | exactly one compile check, no tests |
| COST-27 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-28 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-29 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-30 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-31 | pass | Self-review section |
| COST-32 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-33 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-34 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-35 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-36 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-37 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-38 | n-a | not exercised by this row (no UI design, API, data, deploy or browser surface) |
| COST-39 | pass | Tied/TiedApp drop guards end every fake server and login program; bounded waits; /proc check that the login pid ended |
| USER-1 "Keybindings follow VS Code's default Linux keybindings for e" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-2 "vr-ide is a terminal editor — every mockup or preview show" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-3 "no mockup/design-option round for vr-ide UI work — the lea" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-4 "vr-ide stays self-contained — never change other applicati" | pass | no real ssh; shim ssh and fakes live in temp dirs; installed vr-ide, its state and ~/.claude untouched |
| USER-5 "vr-ide has its OWN hotkey set, one key per command, no alter" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-6 "when the user approves a proposal ('làm theo đề xuất'," | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-7 "when a Claude/Codex session in vr-ide hits a usage limit (5-" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-8 "the team (ai-tool / vr-team) checks for and cleans leftover " | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-9 "once the user says 'treo máy' (away), the run stays in away" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-10 "every status message to the user carries one overall ETA for" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-11 "while away (USER-9) no step of the leader or of any agent ma" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-12 "while away (USER-9) the leader asks nothing and proposes not" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-13 "vr-ide code is the primary decision maker. Every decision th" | pass | code decides: login queued behind a connect, one place per target, command place picked or refused, close workers awaited |
| USER-14 "disk cleanup is done by vr-ide code itself while the IDE run" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-15 "every status message to the user carries the current ETA tab" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-16 "every row whose dependencies are met starts at once, in para" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-17 "while the machine is left running, a rejected or denied tool" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-18 "anything to remember for this project (rules, preferences, E" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-19 "while the machine is left running (away), vr-ide itself must" | n-a | no key, run, away, ETA, team or cleanup behaviour touched |
| USER-20 "Rust builds never run in parallel and never per task. Develo" | pass | one queued cargo check through run-heavy.sh, own target dir (D194); no test, build, clippy or fmt |
- [fix1] read review_S10b.md and D200
- [fix1 code] mod.rs Ending (watch, git, login last), retire_link; lifecycle disconnect_place (remove first, abort same-target connect/handover), reconnect_place/retry_place refill; terminal.rs Enter on ended relogin, close_active; i18n connecting_again (retry_none, retry_final removed); fake close hook
- [fix1 tests] 9 new cases appended to remote_lifecycle_tests.rs
- [fix1 check] cargo check started (background)

## Fix round 1 (review_S10b.md, D200; base 438946b)
unverified: no test run (batch mode). The tree compiles (check below).

### Changes per finding
1. [major, SEC-S4] remote/mod.rs: `Ending` now also carries `login` (the place's login terminal, `TermTab::into_terminal`), `watch` and `git`. `end_later` runs supervisor stop → `remote.shutdown(true)` → drop watch+git → `close_now` (`-O exit` only for an owned master) → signal → drop the login, all on the worker. `end_place_later` no longer hangs up the login on the UI thread.
2. [major] lifecycle.rs `disconnect_place` removes the place first: `close_doc` finds no watcher, so no `WatchSet` call runs on the UI thread. `end_place_later` moves `ws.watch` and `ws.git` to the worker, dropped after `remote.shutdown`. `retire_link` moves `ws.watch` to the worker. `ws.git` stays there: git's `sync_places` rebinds it and carries the test exec, so taking it would lose that.
3. [major] commands/terminal.rs: Enter on an ended tab with `login_of = Some(id)` closes the tab and calls `remote::reopen_login(app, id)`, never `restart`.
4. [major] new tests (a)–(d), below. Code gap found while writing (a): `disconnect_place` now also drops an `ai.pending_add` of the closed place; before, only the picker path cleared it.
5. [minor] commands/terminal.rs: `close_active` → `close_tab_asking`.
6. [minor] `disconnect_place` aborts a connect (`remote::abort`) or a handover (`end_handover`, plus its `RemoteConnect` picker) whose target is the place's.
7. [minor, USER-13] `reconnect_place` decides in code:
   - no connection, Closed, or Failed that cannot be retried (Protocol, Version, or a retryable reason with no supervisor) → `refill`. It starts the connect itself (`remote::reconnect`, filter `!is_live` dropped) and shows the info `rleave.connecting_again`; `add_place` then fills the same place.
   - DifferentServer / DifferentFolder → asked again (`ask_not_same`).
   - otherwise → `retry_place`.
   `retry_place` sends Failed / Closed to `reconnect_place`. i18n: `rleave.retry_none` and `rleave.retry_final` removed ("this window" and "disconnect and connect again" are gone); `rleave.connecting_again` added in en and vi.

### Files (fix round 1)
- crates/vr-ide/src/remote/mod.rs: Ending, end_later, end_place_later, drop_later, retire_link, reconnect (doc + filter)
- crates/vr-ide/src/remote/lifecycle.rs: disconnect_place, reconnect_place, refill, retry_place
- crates/vr-ide/src/commands/terminal.rs: Enter on ended login tab, close_active
- crates/vr-ide/src/i18n/en.toml, vi.toml: + `rleave.connecting_again`, − `rleave.retry_none`, − `rleave.retry_final`
- crates/vr-ide/src/remote_connect_tests.rs: Fake `on_close` hook (`CloseHook`), run inside `close` before it is counted (test-only, outside the listed files)
- crates/vr-ide/src/remote_lifecycle_tests.rs: 9 new tests

### New tests and their red on 438946b (by reading)
| Test | Finding | Red on 438946b |
|---|---|---|
| close_hangs_up_the_login_after_the_helper_and_the_master | 1 | the login was hung up on the UI thread before the worker's shutdown/close: at the counted close `alive(pid)` is false → seen `[(false, true)]` ≠ `[(true, true)]` |
| closing_a_place_on_a_hung_link_does_not_hold_the_window | 2 | `close_doc` → `unwatch` over the cut link waits CALL_DEADLINE (10 s) on the UI thread → `took < CLOSE_WAIT` fails |
| enter_on_an_ended_login_tab_opens_the_place_login_again | 3 | `restart` ran a local shell in the tab (still `login_of`): the new pid's cmdline has no `sleep 31` |
| closing_a_place_ends_its_ai_sessions_picker_and_pending_add_only | 4a | round `closed_has_picker=false`: the closed place's `pending_add` stayed (`pending_add.is_some()` true, expected false). Sessions and picker part pass on 438946b (guards S10b) |
| closing_a_place_drops_its_queued_login_only | 4b | passes on 438946b (guards existing retain); red on c5978ea (stub close) |
| a_hung_master_and_supervisor_do_not_hold_the_close | 4c | passes on 438946b (worker already bounded); guards the bound: close < 500 ms, window close ≤ 5×CLOSE_WAIT |
| save_all_closes_the_place_once_its_save_lands | 4d | passes on 438946b (`leave_when_saved` with `Leave::Place`); red on c5978ea |
| closing_a_place_ends_a_connect_to_its_target | 6 | the connect stayed: `remote_ui.connect.is_none()` fails |
| retry_on_a_closed_link_connects_again_into_the_same_place | 7 | `retry_place` said `rleave.retry_none`, no connect: `remote_ui.connect.is_some()` fails |

Every fake is tied as before: the `Tied`/`TiedApp` drop guards run the remote and terminal shutdown. The logins are `sleep 30` / `sleep 31` started through the fake's `login_cmd`. The `Stuck` connector and the hung close hook wait at most 30 s and are released at the end of their test. Every wait is bounded (COST-39).

Gate command: `cargo test -p vr-ide --lib -- remote_lifecycle close_ssh_tab disconnect_one_of_two user_controlpath drop_shows reopen_login login_needed a_dropped_place close_hangs closing_a_place enter_on_an_ended a_hung_master save_all_closes retry_on_a_closed explorer_tests::section_header_x remote_connect i18n`

### Check (one run, D194 target)
`( cd .claude/worktrees/s10b && $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets )`, log qa-artifacts/S10b/check2.log:
```
    Checking vr-ide v0.1.0 (/home/vu-dev/DEV/vr-ide/.claude/worktrees/s10b/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 3.89s
exit 0
```
0 errors, 0 warnings; no rerun.

### Not done / notes
- Finding 5 has no test of its own: it would need a `file.close` chord that `[terminal]` does not bind. The change is one line, and `close_tab_asking` is already tested.
- `end_places` (window close) still drops the places' watches and git on the UI thread at exit, as before. Out of this round's scope.
- Nothing left running: the check task finished, no process was started.
