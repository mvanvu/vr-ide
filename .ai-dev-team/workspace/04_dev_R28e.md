# R28e notes
## Progress
- step 1: notes created; reading row, AC-R5, SEC-R8, D31, R28d notes.
- step 2: read done (slash.rs ws_*, workspace.rs, app_workspace.rs add/open/D31, folder_picker PickFor, place.rs, remote/mod.rs handover, RemoteFs open_root/browse, wiring tests). Design: RemotePlace keeps the concrete RemoteFs (App::server_fs), PickFor::AddFolder, remote branches in add_root_checked/open_folder_or_workspace (helper open_root on a worker), commands open the server picker, slash args resolved as server paths.
- step 3: code written (place.rs server fs, remote/mod.rs with_server + browse pub(crate), folder_picker AddFolder, app_workspace remote branches + sanitize D31 text, commands/workspace.rs server_picker, slash.rs ws_path/server_arg, i18n add_picker_title en/vi); tests remote_connect_ws_tests.rs (9). Disk was full at first build (env), leader freed it; rebuilding.
- step 4: build ok (only the existing manifest warning about vr-git-write). Related run 390 passed. Red proof done (see below). rustfmt on my files only; guard running.

## Files changed (worktree .claude/worktrees/r28e, base 7c08473)
- crates/vr-ide/src/commands/workspace.rs: `workspace.add_folder` and `workspace.open` open `server_picker` in a remote window (FolderPicker::with_reader over `remote::browse`, start = parent of the active root, title "Add Folder on <target>" / "Open Folder on <target>"); a local window still opens `/ws add ` / `/ws open `.
- crates/vr-ide/src/commands/slash.rs: `/ws add` and `/ws open` take `ws_path`: in a remote window `server_arg` (`~` = server home, a relative path from the active root, text only, no fs call); local = `resolve_arg`, unchanged.
- crates/vr-ide/src/app_workspace.rs (not on the row): remote branches `add_server_root` (inside `add_root_checked`, so it also covers the AI picker's add path) and `open_server_folder` (inside `open_folder_or_workspace`, before the local `in_accounts` canonicalize). The helper's `open_root` runs on the ws job thread; the resolved server path goes to `finish_add` (D31 via `add_checked`) / `finish_open`. Helper errors are sanitized; a non-UTF-8 path is refused. D31 message sanitized in a remote window (SEC-R10). New arm `PickFor::AddFolder`.
- crates/vr-ide/src/folder_picker.rs (not on the row): `PickFor::AddFolder`.
- crates/vr-ide/src/place.rs (not on the row): `RemotePlace::with_server(RemoteFs)`, `App::server_fs()`. The place keeps the typed RemoteFs because `open_root` must register the root on the same RemoteFs the window uses.
- crates/vr-ide/src/remote/mod.rs (not on the row): `take_place` adds `.with_server(h.fs)`; `browse` made pub(crate).
- crates/vr-ide/src/i18n/{en,vi}.toml: one new key, `rconnect.add_picker_title`: en "Add Folder on {target}", vi "Thêm thư mục trên {target}".
- crates/vr-ide/src/lib.rs: `mod remote_connect_ws_tests`. crates/vr-ide/src/remote_connect_wiring_tests.rs: World/world/run_until/picker_ready/pick made pub(crate).
- NEW crates/vr-ide/src/remote_connect_ws_tests.rs (9 tests).

## Evidence
- `cargo test -p vr-ide --lib -- remote_connect slash workspace place_audit nested folder_picker i18n place` -> `test result: ok. 390 passed; 0 failed; 1 ignored`
- `-- remote_connect_ws` -> 9 passed (add opens the server picker + adds; Esc keeps the window; D31 nested Replace; D31 holding Cancel; /ws add relative server path; SEC-R8 local-only folder refused for add and open, local dir unchanged; /ws open replaces with a server folder, link kept; workspace.open server picker; local window unchanged).
- Red proof: the remote branches removed from workspace.rs / app_workspace.rs / slash.rs -> 8 FAILED, local test ok; restored, cmp "restored".

## Deviations / follow-ups
- Files outside the row: app_workspace.rs, folder_picker.rs, place.rs, remote/mod.rs (reasons above).
- Helper root lifecycle: a root opened for an add that is then cancelled at D31, or replaced/removed, stays open on the helper (no `close_root` anywhere yet; same as remove_root today). Follow-up for R29.
- Not in this row: the AI picker's "+ Add folder…" and the welcome "Add workspace" still open the local picker in a remote window (AC-R5 names the AI one). The AI path's add already goes through the remote branch of add_root_checked, but the picker it opens is local. Needs a small follow-up task.
- `/ws add` typed in a remote window has no Tab completion (read_listing is empty in remote, as before).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| server folder picker | remote/mod.rs start_handover, FolderPicker::with_reader | reused (`browse` made pub(crate)) |
| server folder check | RemoteFs::open_root | reused, on the existing ws job (`run_ws_job`) |
| D31 | finish_add / ask_replace_nested | reused unchanged (path-only checks) |
| test world | remote_connect_wiring_tests world() | reused (pub(crate)) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| REAL | pass | real picker over the in-process helper; listing ["other","proj"] from the server, not the local disk |
| EASE | pass | one command opens the picker; Esc closes it and keeps the window; D31 Cancel default |
| AC-R5 (add/open in a remote window) | pass | 9 tests; AI picker "+ Add folder…" is a follow-up (not on this row) |
| SEC-R8 | pass | no local fs call on a server path (open_root on the helper, server_arg text only, in_accounts skipped in remote); test with a folder that exists only locally -> refused, local dir unchanged; place_audit in the related run green |
| SEC-R10 | pass | helper errors and the D31 text sanitized in a remote window |
| BASE-3/51 | pass | red proof 8 failed / restored |
| BASE-10 | pass | related run 390 passed |
| BASE-14/15/COST-9 | pass | long runs in the background, only own processes |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | progress lines |
| BASE-38 | pass | rustfmt only on my files |
Counts: pass 11, n-a 0.
- step 5: guard via run-heavy exit 0 (`Finished dev profile ... in 1m 20s`); related set rerun after rustfmt. Nothing left running. Hand-back: DONE, no staging/commits.

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings

## Round 1 (review_R28e.md)
- r1 step 1: review read; fixing major (AI add folder), minors 1, 2, 4 (5 = ~user); close_root stays R29.
- r1 step 2: fixes written. Tests: 4 new. Red proof done. Related run done, and the guard passed. target/ deleted.

### Changes (round 1)
- Major (AC-R5): fixed. `ai::add_folder` (crates/vr-ide/src/ai/mod.rs; now pub(crate) so the test can call it) opens `commands::workspace::server_picker` with `PickFor::AiAddFolder` when `app.server_fs()` is set. The picker title is "Add Folder on <target>". The pick goes through `add_folder_picked` -> `add_root_checked` (remote branch). Also in `ai::roots_changed`: the pending add's `picked.canonicalize()` (a local fs call) is skipped in a remote window (SEC-R8). Matching is then by exact path. Test `remote_connect_ws_ai_add_folder_opens_the_server_picker` checks the picker kind, title, dir, server listing and the added server folder. Not shown: the AI session starting. The test world has no AI tool configured, so the start is not asserted.
- Minor 1 (SEC-R10): fixed. `App::server_safe` / `server_safe_err` (app_workspace.rs) sanitize text in a remote window only: the added, replaced, already-open and refused-folder notices, the D31 message, and add/open errors. In a remote window an error becomes `WorkspaceError::File(sanitized message)`, so its `Display` (the AI notice) and `message` agree. Test `remote_connect_ws_added_notice_shows_server_names_safely` (server folder "ev\u{202e}il" -> notice and refusal show `<U+202E>`).
- Minor 2: done. AC-R20 does not require it, but a local `/ws open` records the local recent list, so the remote window now does the same. `remember_workspace` in a remote window calls `remote_ui.record_recent(target, roots)` and still writes nothing to the local list. This covers `/ws open` and a D31 replace. At connect the entry is recorded twice, and `record` dedupes it. Test `remote_connect_ws_slash_open_records_the_recent_remote_row` (first row is bob@h /home/bob/other, the 0600 file matches, local recents unchanged).
- Minor 3 (`~user`): fixed. `server_arg` returns `Err` for `~user[/...]`. The helper cannot resolve account names, so the input is refused before anything is sent. New text: `rconnect.tilde_user`, en "~{user} names another account's home, which server folders do not support; type the full path", vi "~{user} là thư mục nhà của tài khoản khác, thư mục trên máy chủ không hỗ trợ cách này; hãy gõ đường dẫn đầy đủ". Test `remote_connect_ws_tilde_user_is_refused` (add and open; no ws job started).
- close_root: not done here (moved to R29, per the leader).

### Evidence (round 1)
- `cargo test -p vr-ide --lib -- remote_connect_ws` -> `13 passed; 0 failed`.
- Red proof: four mutations. (1) AI server branch removed, (2) server_safe/server_safe_err made identity, (3) `~user` check off: 3 FAILED (ai_add_folder, added_notice, tilde_user). (4) record_recent removed: 1 FAILED (slash_open_records). Restored and checked with cmp.
- Related `cargo test -p vr-ide --lib -- remote_connect slash workspace place_audit nested folder_picker place welcome i18n ai_folder` -> `476 passed; 1 failed; 1 ignored`. The failure is `ui::tests::i18n_view_tests::vietnamese_snapshots` (welcome_no_folder_vi_80x24): it is missing the new "SSH: Kết nối tới máy chủ…" welcome row from R28w. That snapshot, ui/welcome.rs and every vi text it uses are identical to master; my vi.toml change only adds two rconnect keys. So it fails on master too: R28w did not re-record the vi snapshot. Not touched here.
- Guard via run-heavy exit 0: `Finished dev profile [unoptimized + debuginfo] target(s) in 17.10s`.

### Rule compliance (round 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-R5 | pass | AI "+ Add folder…" server picker test |
| SEC-R8 | pass | no local picker or canonicalize in a remote window (AI path); place_audit in the related run green |
| SEC-R10 | pass | notices and errors sanitized in remote (test with U+202E) |
| AC-R20 | pass | remote recent row on /ws open; local list unchanged |
| BASE-3/51 | pass | red proof, 4 mutations |
| BASE-10/25 | pass | related run (1 failure from master, see above), guard exit 0 |
| BASE-38 | pass | rustfmt on my files only |
| COST-9 / BASE-54 | pass | target/ in the worktree deleted; nothing left running |
Counts: pass 8, n-a 0.

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings

## Quick pass (review_R28e.md round 1, findings 6 and 7)
- qp step 1: .snap.new deleted from the tree (plain rm, not staged; the leader commits the deletion).
- qp step 2 (finding 7): fixed. In a remote window, `ai::add_folder_picked` sets the AI's pending add before the check runs. The new `ai::folder_resolved(asked, real)` then replaces `picked` with the path the helper resolved. It is called from `add_server_root` when the answer comes at once, and from `drain_ws_job` when it comes late; for that case `WsJob.asked` holds the server path asked for, set only by the remote add. The session therefore starts when the resolved folder becomes a root: at once, late, or after the D31 Replace. With a sync Ok, `roots_changed` starts it and there is no second start. A refusal clears the wait and shows "AI: Add Folder: …". A local window is unchanged: the pending is still set after the check, and `asked` stays None.
- Files: crates/vr-ide/src/ai/mod.rs, crates/vr-ide/src/app_workspace.rs, crates/vr-ide/src/remote_connect_ws_tests.rs; .snap.new deleted.
- Tests: `remote_connect_ws_ai_add_of_a_server_link_answered_late_starts_the_session` (link -> other, ws_job_wait 0) and `remote_connect_ws_ai_add_of_a_nested_server_link_starts_after_replace` (link -> proj/src, D31 Replace). Both check that the start was tried (the test world has no AI tool, so the start reports that) and that the wait is cleared. `-- remote_connect_ws ai_folder` -> 28 passed.
- Red proof: HEAD versions of ai/mod.rs and app_workspace.rs with the new tests -> both FAILED; restored, cmp ok.
- Related `-- remote_connect slash workspace place_audit nested folder_picker place welcome i18n ai_folder ai_picker` -> 480 passed, 2 failed. (a) `place_audit_no_file_rises_above_its_baseline`: only orch/store.rs is listed (ignored, as told). (b) `remote_file_conflict_asks_and_keep_mine_replaces_only_the_version_shown`: passes when rerun alone. That code is not changed by this task, so the failure was flaky under load.
- target/ deleted; nothing left running.
| Rule | Status |
|---|---|
| AC-R5 (AI add of a server link) | pass |
| SEC-R8 | pass (no local call added) |
| BASE-3/51 | pass (red proof) |
| BASE-10/25 | pass |
Counts: pass 4.

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
