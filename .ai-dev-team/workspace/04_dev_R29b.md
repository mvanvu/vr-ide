# R29b — remote lifecycle part 2
## Progress
- start: notes created; reading spec/plan/notes/code. Worktree .claude/worktrees/r29b (branch team/r29b). Side fe. Mode implement.

- restart: coordinator says worktree clean at 04f38f0; continuing from the read step (no file changed yet).
- step 2: code written (terminal.rs spawn_link_login, place.rs become_local, app_workspace.rs release/empty_for_disconnect, remote/mod.rs relogin+end_server+disconnect, lifecycle.rs retry/not-same/leave/disconnect/release_roots, dialog.rs actions, commands/app.rs+remote.rs, place_table rows, session [remote], i18n [rleave]). Next: compile.
- step 3: tests written (remote_lifecycle_tests.rs R29b block), tui harness qa-artifacts/R29b/{setup.sh,tui_r29b.py} with abort on missing picker/remote window (m1). Waiting on first compile.
- step 4: 33 remote_lifecycle tests pass; 8 snapshots recorded once (q_leave/q_not_same en/vi 120x40/80x24), checked by eye. Red proof: 6 mutations (ask_not_same, retry, ask_leave, release_roots, session remote_snapshot, reopen_login) -> 12 FAILED; m2 mutation (drop instead of bounded stop) -> window_close test FAILED; restored, cmp ok. Next: related run + remote_guard.
- step 5: related run 790 passed, 3 failed -> fixed: i18n scanner needs literal keys (lifecycle.rs refactored), login test clock made slower (10 tries ran out under load). remote_guard 7 passed. Rerun i18n+remote_lifecycle 64 passed. Next: binary build for tui.
- step 6: real --tui with fake-ssh + real helper passed in en/vi 120x40 + 80x24 (login tab reopened, back, hidden; disconnect question names 1 remote terminal; -O exit in ops.log; helper ssh gone; window local, title vr-ide; quit leaves nothing). rustfmt on own files. Next: guard + final verify.
- step 7: guard exit 0; final related run 777 passed; target-r29b deleted; nothing left running. Hand-back DONE, no staging/commits.

Tools available: Agent, Artifact, Bash, Edit, Read, Skill, ToolSearch, Write, SubagentHandback (+ Claude Docs MCP, unused).

## AC mapping (the row's AC numbers were guesses)
Spec 01_spec-remote.md lifecycle steps 7 (login tab once), 8 (back), 9 (disconnect/close) and the screens table (status "failed (Retry)", dialogs "different server on reconnect", "close with running processes"). ACs: AC-R13 (the login tab opens again once per cycle; "failed" with a Retry action), AC-R16 (one question naming unsaved files, remote terminals and agents; then server processes end, the helper exits, `ssh -O exit`, no ssh of the window left), AC-R18 (another server/folder: stop, send nothing, say so), AC-R20 (session: no server path in local fields; `--session` after a remote window = welcome + recent row, no auto connect). SEC-R9, SEC-R16, SEC-R17 (Retry only re-runs the supervisor's own cycle), SEC-R20 (close question counts), SEC-R24 (`-O exit` on close), SEC-R8 (no local use of server paths; the fence is taken down only after the window is emptied), SEC-R10 (target and file names sanitized).

## Files changed (worktree .claude/worktrees/r29b, base 04f38f0)
- crates/vr-ide/src/remote/lifecycle.rs: LoginNeeded opens the login tab (`super::reopen_login`), Reconnecting/Reconnected hide it, an ended login tab closes with one notice; Failed(GaveUp|Connect) notice says how to retry; Failed(DifferentServer|DifferentFolder) opens the "Not the Same Server/Folder" question (Disconnect / Keep open, Keep open selected); `retry`; `Leave`, `Counts`, `counts`, `counts_text`, `ask_leave`, `answer_leave` (Save all waits for server saves via `RemoteUi.leaving`, stops on a refused one), `disconnect`, `disconnect_now`, `release_roots`; `Life::take_supervisor`.
- crates/vr-ide/src/remote/mod.rs: `RemoteUi.leaving`, `RemoteUi::login_hidden`; `reopen_login`, `hide_login`, `drop_ended_login`; `open_login` uses `spawn_link_login`; `bounded`, `end_server` (supervisor `stop()` joined within CLOSE_WAIT = m2, then `Remote::shutdown(true)` within CLOSE_WAIT), `disconnect` (end_server + `-O exit` + login tabs closed); `shutdown` calls end_server first.
- crates/vr-ide/src/session.rs: `Session.remote: Option<RemoteSection>` (`[remote] host, folders`); `snapshot` of a remote window = `remote_snapshot` (all path fields empty, AI sessions empty); `sanitize` clears every local path field when `[remote]` is present and drops a section `remote_recent::Entry::new` refuses; `restore` of a remote section records the recent remote row only (no connect, nothing opened).
- crates/vr-ide/src/commands/app.rs: `app.quit` in a remote window asks the one question (`ask_leave(Quit)`) instead of the terminal question + the files question.
- Not on the row, needed: crates/vr-ide/src/commands/remote.rs (`remote.disconnect`, `remote.retry`), crates/vr-ide/src/place_table.rs (2 rows, Any), crates/vr-ide/src/commands/dialog.rs (actions `RemoteLeave(Leave)`, `RemoteNotSame`; close_root on a refused D31 question and a cancelled `/ws open` switch), crates/vr-ide/src/app_workspace.rs (`release_roots` after remove / D31 replace / switch; `close_sessions` pub(crate); `empty_for_disconnect`), crates/vr-ide/src/place.rs (`App::become_local`: place back to local, fence disarmed; doc comments updated), crates/vr-ide/src/commands/terminal.rs (`spawn_link_login` + private `spawn_here`: the link's local ssh login also starts in a remote window, where `spawn_sized` refuses local programs).
- crates/vr-ide/src/i18n/{en,vi}.toml: own section `[rleave]` (33 keys each) + command titles `remote.disconnect`, `remote.retry`.
- crates/vr-ide/src/remote_lifecycle_tests.rs: 18 new tests (33 total), local `settle` also drains the ws job; 8 new snapshots `vr_ide__remote_lifecycle_tests__remote_lifecycle_q_{leave,not_same}_{en,vi}_{120x40,80x24}.snap`.
- Team files: qa-artifacts/R29b/{setup.sh, tui_r29b.py, tui-*/ , tui-*.log}; capabilities.md entry.

## New states
| State | Shown | Keys / exit | quit / Esc / error / second request |
|---|---|---|---|
| Login tab reopened (LoginNeeded) | tab "SSH login: <target>" shown with the keys + notice | user answers ssh; master back → Reconnecting → tab out of view (holds the master) | a second LoginNeeded in the cycle opens nothing (tab exists); tab ended → closed + notice, supervisor goes on to GaveUp → Retry; quit: tab reaped by the terminal shutdown |
| Not the same server/folder | question, Keep open selected | Disconnect → the leave question / disconnect; Keep open / Esc → window stays (Failed, nothing sent) | another dialog open → only the notice; Retry → "cannot be retried" |
| Leave question | counts message; [Save all, Discard, Cancel] or [Close/Disconnect, Cancel], Cancel selected | Esc/Cancel → nothing | Save all with server saves → `leaving` until no place job; refused/failed save → "not closed: a file is still unsaved"; window close during it → end_server clears `leaving` |
| Disconnected | empty local welcome, title `vr-ide`, notice | — | late ws job dropped; place jobs cleared; fence disarmed after the window is empty |

## Evidence (trimmed real output)
- `cargo test -p vr-ide --lib -- remote_lifecycle` → `test result: ok. 33 passed; 0 failed` (state counts: link states 7 (R29a) + login reopened/hidden, ended login, not-same server/folder, retry after GaveUp (10 → 20 launches), retry in Connected/Reconnecting/local, leave question quit/disconnect, refused Save all, Discard to recovery, disconnect, bounded close, session snapshot/sanitize/restore, close_root on D31 cancel/remove/replace).
- Red proof (BASE-51, copies in qa-artifacts/R29b, restored + cmp "restored"): 6 mutations (ask_not_same, retry, ask_leave → always "nothing to ask", release_roots no-op, session remote_snapshot removed, reopen_login → false) → `21 passed; 12 failed`; m2 mutation (`drop(sup)` instead of the bounded `stop()`) → `remote_lifecycle_window_close_waits_for_the_supervisor_within_a_bound` FAILED ("the supervisor's thread was joined"). Green again after restore.
- First related run: `790 passed; 3 failed` → two i18n scanner failures (non-literal keys in lifecycle.rs; refactored to literal keys) and the login test's clock (30 ms waits used up the 10 tries under load; now 300 ms). Fixed.
- Final related run `-- remote_lifecycle session remote_connect place i18n dialog nested workspace quit terminal slash welcome ai_folder remote_terminal remote_file` → `test result: ok. 777 passed; 0 failed; 1 ignored`.
- `cargo test -p vr-ide --test remote_guard` (AC-R17 sweep incl. the 2 new commands, fence armed) → `test result: ok. 7 passed; 0 failed`.
- Snapshots recorded once (INSTA_UPDATE=always), checked by eye: 80x24 en `┌ Disconnect from h ─…┐ │ Disconnecting ends the SSH workspace on h: 1 unsaved file │ (main.rs). Discard keeps a copy in the recovery folder. │ [Save all] [Discard] [Cancel]`; vi not_same box wraps cleanly with `[Ngắt kết nối] [Giữ mở]`. A stray .snap.new was removed; rerun with no update → ok.
- Real --tui (qa-artifacts/R29b: setup.sh, tui_r29b.py; real binary built with VR_SERVER_MANIFEST=<main>/dist/server/manifest.toml, real helper beside it, vr-remote's fake-ssh as `ssh`, temp HOME/state under /tmp/r29b-tui, removed; never a real host, never ~/.ssh). m1: the harness aborts (SIGHUP to the IDE, exit 1) when the picker, the typed temp path or the remote window does not show. Flow: ctrl+f1 → bob@fakehost → picker → temp folder → remote window → master file removed + helper ssh killed by its pid → login tab → back → Toggle Terminal (remote shell) → hide → F1 "SSH: Disconnect" → question → Disconnect → ctrl+q. All 4 configs (en/vi × 120x40/80x24):
  title: vr-ide — [SSH: bob@fakehost] /tmp/r29b-tui/home/proj
  login tab opened: True / back after login: True / login tab hidden: True
  box (vi 120x40): Ngắt kết nối sẽ kết thúc không gian làm việc SSH trên bob@fakehost: 1 terminal trên máy chủ. [Ngắt kết nối] [Hủy]
  local again: True / title after: vr-ide / ops.log after disconnect: ['exit'] / helper ssh alive after disconnect: False / alive after ctrl+q: False
  status rows: `SSH: bob@fakehost — disconnected, reconnecting (1)` → `— login needed  TERM  SSH login: bob@fakehost` → `— reconnecting (2)` → `SSH: bob@fakehost`.
  en 120x40 "names the terminal: False" is the screen emulator only: the box reads `…bob@fakehost: 1 53m remote terminal.` (a colour escape split across two reads); the 06_question.txt dump shows `1 remote terminal.` After every run `ps | grep r29b-tui` → nothing.
- Guard via run-heavy `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile … in 1m 20s`, GUARD_EXIT 0.

## Deviations / decisions to confirm
- `remote.disconnect` turns the window local again (`App::become_local`, `vr_core::fence::disarm`). place.rs said "nothing turns it back"; the spec's step 9 says disconnect "returns to the empty welcome state", and a fenced, empty window could not open a local folder. The fence comes down only after `empty_for_disconnect` closed every tab, terminal, AI session, place job and pending ws job and emptied the workspace. Reviewer please check this against SEC-R8.
- The fence question keeps R29a's notice too (it stays after the question is answered).
- Leave question defaults to Cancel (also with unsaved files; the local quit question defaults to Save all).
- Session `[remote]` keeps the panel layout (terminal position/size, AI width) but no path field and no AI session.

## Out of scope noticed
- `release_roots` runs on a thread: a re-add of the same folder within milliseconds of its close could race the close (helper root closed after the re-open). Not seen in tests.
- The status-row segment is not clickable for Retry (status_bar.rs not on the row); Retry is the `SSH: Retry Connection` command, named in the failed notice.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| login tab | remote/mod.rs open_login, Backend::login | reused (spawn switched to spawn_link_login) |
| bounded wait | remote/mod.rs close_now | generalised to `bounded` |
| unsaved / discard | commands/app.rs answer_quit, App::keep_discarded, save_doc | reused |
| closing everything | app_workspace switch_workspace / close_sessions | reused in empty_for_disconnect |
| server root close | RemoteFs::close_root | reused |
| recent remote row | RemoteUi::record_recent, remote_recent::Entry::new (validation) | reused |
| test worlds | remote_connect_wiring_tests world/pick/run_until, Fake.login_cmd/closes/handles | reused |
| tui driver | qa-artifacts/R29a/tui_r29a.py | adapted + abort (m1) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| REAL | pass | real Supervisor cycles with test connectors; real --tui with the real helper, 4 configs |
| EASE | pass | one question with counts, Cancel/Keep open default; login tab shown once and hidden again; failed notice names the Retry command |
| AC-R13 (login once per cycle, Retry) | pass | login_needed_opens_the_login_tab_once_then_hides_it; retry_after_the_tries_ran_out; tui |
| AC-R16 (close question, processes end, -O exit) | pass | quit_asks_once…, disconnect_ends_terminals_helper_and_master… (server shell gone, closes=1, state Closed); tui ops.log ['exit'], helper gone |
| AC-R18 / SEC-R16 (not the same) | pass | not_the_same_server_or_folder_asks_keep_open_first |
| AC-R20 / SEC-R9 (session) | pass | session_keeps_only_the_remote_section, …clears_local_fields_on_load, …restore…opens_nothing (decoy untouched) |
| SEC-R8 | pass | remote_guard 7 passed; place_audit in the related run green; fence down only after the window is empty |
| SEC-R10 | pass | target via target_text/sanitize, file names sanitized in counts; SERVER_HOST never shown (asserted) |
| SEC-R17 | pass | Retry only sends Msg::Retry to the window's own supervisor |
| SEC-R20 / SEC-R24 | pass | counts text test; -O exit on disconnect/close |
| R28e rider (close_root) | pass | server_folders_let_go_are_closed_on_the_helper (D31 cancel, remove, replace); `/ws open` cancel via dialog hook |
| review_R29a m1 / m2 / m3 | pass | harness abort; bounded `Supervisor::stop` + mutation test; one-Life reconnect test asserts 1 then 0 "lost" notices |
| USER-2 | pass | code, comments, en catalog in English; vi catalog filled |
| USER-8 | pass | CARGO_TARGET_DIR=target-r29b, deleted |
| BASE-3/51 | pass | red proof 12 + 1 failed, restored with cmp |
| BASE-10/25 | pass | related set 777 passed + remote_guard; guard exit 0 |
| BASE-14/15/COST-9 | pass | long runs in the background; helper ssh killed by its recorded pid only; nothing left running |
| BASE-16 | pass | Reuse table, capabilities.md entry |
| BASE-19 | pass | progress lines |
| BASE-38 | pass | rustfmt only on my files |
| COST-15 | pass | snapshots recorded once |
Counts: pass 21, n-a 0.

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
## Round 1 (review_R29b.md)
- r1 step 1: review read; reworking become_local into a reset to a fresh empty local window (H1-2, M3-4, L5-7).
- r1 step 2: fixes written (place.rs become_local reset + leftovers guard, git.rs reset_place, remote::reset, lifecycle ask_not_same closes the picker, counts one pass, /ws open early returns release roots, i18n 6 keys); 3 new tests; red proof 3 FAILED (6 mutations), restored cmp ok. Next: related set, remote_guard, tui, guard.
- r1 step 3: brief set 292 passed, remote_guard 7 passed, guard exit 0, real tui 4 configs passed; target-r29b deleted; nothing left running.

### Changes (round 1)
- `App::become_local` (crates/vr-ide/src/place.rs) is now a reset to a fresh, empty local window and returns bool. It is refused with one error notice, and the window stays fenced, while anything is still open: server folders, tabs, terminals, AI sessions, or a pending place job / ws job (`place_leftovers`; this replaces the debug_assert). Otherwise it closes every modal (dialog, palette, folder picker including the server picker, explorer menu), sets the place to local and disarms the fence. It then drops and recreates git (`git::reset_place`: shutdown, a fresh `GitState` with the settings-like fields carried over, `git.server` gone, restart when started), the place watcher (`None`, `explorer.watched` cleared), the explorer fs (`explorer::attach`: fresh LocalFs, caches cleared), the place jobs (`Default`) and the remote side (`remote::reset`: a fresh `RemoteUi` with the same backend, recent list re-read from its file). `disconnect_now` shows "disconnected" only when the reset happened.
- HIGH 1: fixed. `ask_not_same` closes an open server folder picker before it asks (an AI add waiting for it is dropped), and `become_local` closes any picker. Test `remote_lifecycle_not_same_over_a_server_picker_closes_it_and_nothing_local_follows`: picker open → not-same → closed → Disconnect → local. A late pick of the decoy path (it exists on this disk) does nothing: workspace and docs stay empty.
- HIGH 2: fixed. Test `remote_lifecycle_disconnect_resets_git_watcher_explorer_and_jobs_for_the_next_connect`: after disconnect `git::server_binding` is None and a local `git init -b trunk` repo shows branch "trunk". After a second connect, git is bound to the new place fs (`Arc::ptr_eq`).
- MEDIUM 3 / 4: fixed. Same test: the place watcher is None after disconnect, the explorer fs is Local with no Remote. After the second connect the explorer lists through the new link (`ptr_eq` with `app.fs()`), and a server change to main.rs reloads the tab through the new watch set.
- LOW 5: fixed. `counts` classifies the tabs in one pass, with no subtraction.
- LOW 6: fixed. It is now the runtime guard above. Test `remote_lifecycle_going_local_is_refused_while_anything_is_open` ("still an SSH workspace: server folders, tabs still open", window stays remote).
- LOW 7: fixed. `release_roots(ws.paths())` is called on every early return of `open_workspace`, `open_workspace_closing_sessions` and `answer_open_workspace` (a refused switch, a Save all that does not save everything, a failed recovery write). It is a no-op in a local window and keeps paths that are still roots.
- Files (round 1): place.rs, git.rs (`reset_place`, cfg(test) `server_binding`), remote/mod.rs (`reset`), remote/lifecycle.rs, app_workspace.rs, i18n en/vi (`[rleave]` +6 keys: not_empty, left_*), remote_lifecycle_tests.rs (+3 tests, 36 total).

### Evidence (round 1)
- Red proof: 6 mutations (no git reset, no watcher drop, no explorer attach, guard off, picker not closed in become_local and in ask_not_same) → `33 passed; 3 failed` (the 3 new tests). Restored, cmp "restored".
- `cargo test -p vr-ide --lib -- remote_lifecycle session remote_connect place` → `test result: ok. 292 passed; 0 failed`. A wider set (adds i18n git dialog nested workspace) → `497 passed; 0 failed`.
- `cargo test -p vr-ide --test remote_guard` → `test result: ok. 7 passed; 0 failed`.
- Real --tui (qa-artifacts/R29b/tui-r1-*): en/vi at 120x40 and 80x24 all show the login tab opened, back after login, login tab hidden, the question, local again, title after `vr-ide`, `ops.log ['exit']`, helper ssh not alive, alive after ctrl+q False. In en 120x40 the box reads `…1 53m remote terminal.`: a colour escape split across two reads by the emulator, as in round 0. `ps | grep r29b-tui` → nothing.
- Guard via run-heavy → `Finished dev profile … in 11.99s`, GUARD_EXIT 0. The first try failed to compile `git.test_exec` (a cfg(test) field) outside tests; that is fixed with `#[cfg(test)]`.

### Rule compliance (round 1)
| Rule | Status | Evidence |
|---|---|---|
| SEC-R8 | pass | picker closed + guard before disarm; tests above; remote_guard 7 passed |
| AC-R16 | pass | disconnect tests + tui |
| REAL | pass | second real connect over the testkit helper; real tui |
| USER-2 | pass | English code/comments, vi keys filled |
| BASE-3/51 | pass | red proof 3 failed / restored |
| BASE-10/25 | pass | brief set + remote_guard, guard exit 0 |
| BASE-14/15/COST-9 | pass | background runs, own pids only, target deleted, nothing running |
| BASE-38 | pass | rustfmt only on my files |
Counts: pass 8, n-a 0.

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
## QC fix (05_qc_report.md R29a+R29b, SEC-R8/AC-R17)
- qc step 1: report read; close_doc -> is_config_file -> canonicalize on a server path.
- qc step 2: fix in config_reload.rs config_kind (remote window: lexical compare with the config files' own paths, never resolves the given path); closes every caller (close_doc, rewatch, save, watch events). Tests: remote_lifecycle_closing_a_remote_tab_never_resolves_its_server_path_locally (decoy symlink at the server path -> settings.toml), place_audit_local_state_entries_check_the_place_before_the_disk (new audit rule). Red proof: guard off -> both FAILED; restored, cmp ok. Next: related, remote_guard, guard.
- qc step 3: final related 340 passed, remote_guard 7 passed, guard exit 0; target-r29b deleted; nothing left running.

### Changes (QC fix)
- Cause: `App::close_doc` (and `rewatch`, the save paths, every watch event via `config_file_changed`) asks `is_config_file` → `config_kind` → `identity(p)` = `std::fs::canonicalize(p)`. For a remote tab or a server watch event, `p` is a server path, so this disk got a readlink of every component of it.
- Fix (crates/vr-ide/src/config_reload.rs `config_kind`): in an SSH workspace the given path is only compared, lexically, with the config files' own local paths (as written and as resolved; both are vr-ide's own state). It is never resolved. This one guard covers every caller. A remote window cannot open settings.toml/keymap.toml as a tab (LocalOnly in the place table), and the local watcher reports config changes under their real path, so live config reload in a remote window still works. Local windows are unchanged.
- Audit of close_doc's other callees: `ws_watcher().unwatch` (the server watch set in a remote window), `git.forget_doc` (in-memory maps), `syntax.remove` (memory). No local fs call.
- Test `remote_lifecycle_closing_a_remote_tab_never_resolves_its_server_path_locally` uses the decoy as the spy. The server path also exists locally as a symlink to settings.toml, and any local resolution would report it as the settings file. Checks: `is_config_file(server path)` is false, the tab closes, a watch event on that path does not read the settings (language unchanged after settings.toml says vi), and a local window still resolves links to its config file.
- Place audit (item 3): it could not catch this. The audit is lexical per file and exempts LOCAL_STATE files (config_reload.rs is one), so a server path flowing from app.rs into an exempt helper is invisible. Cheap rule added: `LOCAL_STATE_ENTRIES` in place_audit_tests.rs lists exempt functions that are also handed workspace paths (first row: `config_reload.rs fn config_kind`). `place_audit_local_state_entries_check_the_place_before_the_disk` asserts that each such function checks `self.is_remote()` before its first disk call (`identity(`, `canonicalize`, `std::fs`, `fs::`, `metadata(`). A future exempt helper that takes such paths gets a row.
- Flake found on the way: `remote_lifecycle_login_needed_and_failures_give_one_notice_each` failed once (1 of 4 runs). `Remote::set_state` sets the state before it sends the event, so `drive` could return before the notice. `drive` now ticks once more 30 ms after the state is reached, and that test waits for its notice. Afterwards 5 runs in a row passed with 37 tests each.
- Files (QC fix): crates/vr-ide/src/config_reload.rs, crates/vr-ide/src/place_audit_tests.rs (not on the row; it holds the audit rule), crates/vr-ide/src/remote_lifecycle_tests.rs.

### Evidence (QC fix)
- Red proof: the remote guard in `config_kind` turned off → `place_audit_local_state_entries_check_the_place_before_the_disk` FAILED and `remote_lifecycle_closing_a_remote_tab_never_resolves_its_server_path_locally` FAILED. Restored, cmp "restored".
- `cargo test -p vr-ide --lib -- remote_lifecycle session remote_connect place config_reload remote_file` → `test result: ok. 340 passed; 0 failed`.
- `cargo test -p vr-ide --test remote_guard` → `test result: ok. 7 passed; 0 failed`.
- Not rerun: QC's strace harness, which needs their own sshd. My fake-ssh harness puts the "server" on this same disk, so strace cannot separate server paths from local ones there. The unit test with the decoy symlink stands in for it.
- Guard via run-heavy → `Finished dev profile … in 5.70s`, GUARD_EXIT 0.

### Rule compliance (QC fix)
| Rule | Status | Evidence |
|---|---|---|
| SEC-R8 / AC-R17 | pass | config_kind guard; decoy-symlink test; new audit rule; remote_guard 7 passed |
| BASE-3/51 | pass | red proof 2 failed / restored |
| BASE-10/25 | pass | related 340 passed, guard exit 0 |
| BASE-14/15/COST-9 | pass | background runs, target deleted, nothing running |
| BASE-38 | pass | rustfmt only on my files |
| USER-2 | pass | English code and comments |
Counts: pass 6, n-a 0.

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
