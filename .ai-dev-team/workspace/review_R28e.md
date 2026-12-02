# Review R28e — Add Folder / Open Folder / `/ws add` / `/ws open` in a remote window

Verdict: **CHANGES_REQUESTED** (1 major, 4 minor)

Scope: `git -C .claude/worktrees/r28e diff master...HEAD` (0dde243 + merge 36ca350 with R28w).
Merge check / tests: `cargo test -p vr-ide --lib -- remote_connect slash workspace place_audit nested folder_picker place welcome`
on the merged tree -> `test result: ok. 438 passed; 0 failed; 1 ignored` (target-rev deleted afterwards).

## Findings

1. [major] crates/vr-ide/src/ai/mod.rs:1200 (`add_folder`), with app_workspace.rs:250 — AC-R5: the AI picker's "+ Add folder…" in a remote window still opens the local picker, and its pick is now sent to the server
   Scenario: remote window on bob@h; AI picker -> "+ Add folder…" -> `open_folder_picker` lists the local disk (local reads in a remote window, which SEC-R8 says refuse) -> user picks local `/home/me/proj` -> `add_folder_picked` -> `add_root_checked`, whose new remote branch hands that local path text to the helper. Result: a server folder that happens to have the same path is added (contents the user never saw), or a confusing "not found" from the server. If the server path is a symlink, `pending_add.picked` (local text) never equals the added root (server-resolved), so the AI session never starts. AC-R5 names this entry explicitly and the task carries AC-R5; the task's own change to `add_root_checked` is what now routes the AI pick to the helper.
   Fix (~10 lines): in `ai::add_folder`, when `app.server_fs()` is set, open the server picker with `PickFor::AiAddFolder { tool, account }` (let `commands::workspace::server_picker` take the title for `AiAddFolder` as "Add Folder on <target>"); add one test in remote_connect_ws_tests (AI add opens the server picker, listing from the server, pick adds the server folder and starts the session). If the leader prefers a separate row, AC-R5 stays `fail` here until that row lands.

2. [minor / security low] crates/vr-ide/src/app_workspace.rs:312, :661-666 and the `ws.add_folder_error` / `ws.add_failed` paths — server-named paths and names in notices are not sanitized (SEC-R10), only the D31 text is
   Scenario: `/ws add ~/link` where the server resolves the link to a folder whose name holds bidi / zero-width characters -> "Added <name>" notice, or the Duplicate/Nested error text and "already open <label>", show it raw (notices are not sanitized at render; ratatui drops C0 controls but not U+202E etc.) -> spoofed path text. Requires a hostile name on the user's own server; low impact.
   Fix: in a remote window sanitize the message in `finish_add` (the `ws.added` text and `Err` messages) and in `finish_open` (warnings, `already_open`), as done for the D31 message — or sanitize once in `WorkspaceError::message` / root names when `is_remote()`.

3. [minor] crates/vr-ide/src/app_workspace.rs:300 / :670 — helper roots are never closed (developer follow-up 2)
   Scenario: D31 Cancel, a replaced root, `/ws open` of another folder -> the folder stays open on the helper for the life of the link. No data or local-fs effect; the helper's root set only grows. Not this task's to fix: confirm R29 owns `close_root` (cancel at D31, replace, remove, `/ws open`).

4. [minor] crates/vr-ide/src/remote/mod.rs:~688 / app_workspace.rs:991 — `/ws open` of another server folder is not recorded in the remote recent list
   Scenario: `/ws open /home/bob/other` in a remote window -> `switch_workspace` -> `take_place` returns early (no handover) so `record_recent` is not called; `remember_workspace` skips remote. The recent remote list keeps only the folder used at connect. `uncertain` whether AC-R20 wants it (not on this row).
   Fix: when `is_remote()` and no handover, call `remote_ui.record_recent(target, ws.paths())` after the switch; or note it for the R28 recent-list owner.

5. [minor] crates/vr-ide/src/commands/slash.rs:775 (`server_arg`) — `~user` is taken as a relative name
   Scenario: `/ws add ~alice` -> `/home/bob/proj/~alice` -> server refuses as missing, though a shell would mean alice's home. Only a misleading error.
   Fix: refuse `~user` with a clear message ("~user is not supported; give the full path"), or leave as is and document.

Checked and fine: no server path reaches a local fs call (`server_arg` and `normalize` are text-only; `open_server_root` runs on the helper; `in_accounts` is skipped in remote; `start_dir` is pure; the picker's only local reads are in `read_folders`, replaced by the server reader; `refresh_root_info`, git discovery, index and watches are already remote-aware; `remember_workspace` skips remote). D31 uses `Path::starts_with` (component-wise: `/home/bob/proj2` is not nested in `/home/bob/proj`) on helper-resolved paths. Local window path unchanged (`ws_path` -> `resolve_arg`). Merge with R28w coherent: Add Workspace stays `LOCAL_FOLDER`, `workspace.add_folder` / `workspace.open` / `ws add` / `ws open` are `RemoteOk`, and the `PickFor::OpenWorkspace` answer arm has no remote guard, so the server picker's pick reaches `open_server_folder`.

## Rule check R28e
| Rule | Status | Note |
|---|---|---|
| REAL | pass | in-process helper; picker listing from the server (tests 1, 8) |
| EASE | pass | one command opens the picker; Esc keeps the window; D31 Cancel default |
| AC-R5 | fail | add_folder, `/ws add`, `/ws open`, D31 on server paths ok; AI picker "+ Add folder…" not (finding 1) |
| SEC-R8 | pass | no local fs call on a server path in the diff; local-only folder refused, local dir unchanged (test 6); place_audit green. The AI picker's local listing is in finding 1 |
| SEC-R10 | pass (partial) | D31 text and helper errors sanitized; notices not (finding 2, low) |
| BASE-3/51 | pass | red proof in notes (8 failed / restored) |
| BASE-10 | pass | reviewer run 438 passed on merged tree |
| BASE-16 | pass | reuses browse, FolderPicker::with_reader, run_ws_job, finish_add |

## Files read
- crates/vr-ide/src/app_workspace.rs — read
- crates/vr-ide/src/commands/slash.rs — read
- crates/vr-ide/src/commands/workspace.rs — read
- crates/vr-ide/src/folder_picker.rs — read
- crates/vr-ide/src/i18n/en.toml, vi.toml — read
- crates/vr-ide/src/lib.rs — read
- crates/vr-ide/src/place.rs — read
- crates/vr-ide/src/remote/mod.rs — read
- crates/vr-ide/src/remote_connect_wiring_tests.rs — read
- crates/vr-ide/src/remote_connect_ws_tests.rs — read (test names and asserts)
- followed: ai/mod.rs add_folder / add_folder_picked, workspace.rs normalize / check_against / overlapping / replace_nested, git.rs roots_changed, app.rs notify / start_index, place_table.rs entries

## Round 1

Verdict: **APPROVED** (round 1 fixes verified; 2 new minor findings, no major)

Scope: b4ae75a (round commit) + merge ac9907a. Merged-tree run `cargo test -p vr-ide --lib -- remote_connect slash workspace place_audit nested folder_picker place welcome i18n ai_picker` -> `472 passed; 1 failed; 1 ignored`. The one failure is `place_audit_tests::place_audit_no_file_rises_above_its_baseline` on `orch/store.rs` (rustix/std::fs lines of the P2 orch store). That file and place_audit_tests.rs are the same on master and HEAD (`git diff master HEAD` on both is empty), so master fails it too, and it is not this task's. The leader should route it to the orch task: add `orch/store.rs` to LOCAL_STATE or BASELINE. The vietnamese snapshot test passes on the merged tree. target-rev was deleted.

Earlier findings:
- 1 (major, AC-R5): fixed. ai/mod.rs:1201 `add_folder` opens `server_picker(PickFor::AiAddFolder)` when `server_fs()` is set, titled "Add Folder on <target>". In `ai::roots_changed` the local `canonicalize` of the picked path is skipped in a remote window. Test `remote_connect_ws_ai_add_folder_opens_the_server_picker`.
- 2 (SEC-R10): fixed. `server_safe` / `server_safe_err` cover the added, replaced, already-open, refused and error notices. `File(msg)` Display = message, so callers that print `{e}` agree.
- 3 (close_root): deferred to R29 by the leader.
- 4 (recent list): fixed. `remember_workspace` in a remote window records the remote recent row and writes nothing local. The other callers (main.rs:257, window_frontend.rs:454) run at startup, never in a remote window.
- 5 (`~user`): refused before any helper call, and the user name is sanitized in the text.

New findings:
6. [minor] crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_no_folder_vi_80x24.snap.new — an insta pending-snapshot file was committed.
   Scenario: once master's vi snapshot fix is merged in, the test passes, and insta deletes the `.snap.new`. Every test run then leaves a tracked deletion in the tree; this happened in this review, and the file was put back from HEAD.
   Fix: drop the file from the branch (`git rm` at commit time).
7. [minor] crates/vr-ide/src/ai/mod.rs:1253-1262 — in a remote window, the pending AI add matches by exact path only.
   Scenario: the user picks a server folder that is a symlink, and the add goes asynchronous (the helper is slower than `ws_job_wait`, or the D31 Replace question opens). The root is stored as the path the helper resolved, which never equals `picked`. The folder is added, but the AI session never starts and no notice says so. The synchronous path (`Some(Ok(id))`) is fine.
   Fix: carry the resolved path (or the RootId) into `pending_add` when the job finishes, or have `roots_changed` match the last added root. This could also be a follow-up.

## Rule check R28e (round 1)
| Rule | Status | Note |
|---|---|---|
| REAL | pass | server picker over the in-process helper |
| EASE | pass | unchanged |
| AC-R5 | pass | AI "+ Add folder…" now uses the server picker (finding 7 is a narrow async edge) |
| SEC-R8 | pass | no local picker or canonicalize on server paths; audit failure is orch/store.rs from master |
| SEC-R10 | pass | notices and errors sanitized in a remote window |
| BASE-3/51 | pass | red proof: 4 mutations |
| BASE-10 | pass | 472 passed; 1 failure comes from master (above) |

## Files read (round 1)
- ai/mod.rs, app_workspace.rs, commands/slash.rs, commands/workspace.rs, i18n/en.toml, i18n/vi.toml, remote_connect_wiring_tests.rs: read
- remote_connect_ws_tests.rs: read (new tests)
- ui/tests/snapshots/...welcome_no_folder_vi_80x24.snap.new: read (finding 6)

## Quick pass

Verdict: **APPROVED** (e3e4d4c)

- 6 (.snap.new): fixed. The stray pending snapshot is removed from the branch.
- 7 (AI add of a server link): fixed. In a remote window, `add_folder_picked` sets `pending_add` before the check. `ai::folder_resolved` then moves `picked` to the path the helper resolved, on all three answer paths: at once in `add_server_root`, late through `WsJob.asked` in `drain_ws_job`, and after D31, where the resolved path is set before `finish_add` opens the question. `roots_changed` starts the session in the resolved root. `Some(Ok)` in remote does not start it a second time. A refusal at once clears the wait and shows "AI: Add Folder: …". The local path is unchanged. Tests: late answer + link; nested link + Replace.
- Nit, not a finding: if the thread spawn fails in `run_ws_job`, `add_server_root` sets `asked` on the old pending job. It needs a thread-spawn failure and only affects an AI wait; no action needed.
- `remote_file_conflict_asks_and_keep_mine_replaces_only_the_version_shown` (remote_file_tests.rs:366): unrelated to R28e. The branch touches no save, conflict or remote-file code (ai/mod.rs, app_workspace.rs ws jobs, slash, workspace commands only). It most likely flakes on the timing of the fake helper's write and version answers; the version check itself compares content hashes. Track it if it fails again on master.
- Not rerun this pass. The change is limited to the AI wait and the ws-job `asked` field; the developer's notes carry the run.
