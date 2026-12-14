# Review S2-3 (round 1, opus) — commit d6436151 vs 9c47ae74, worktree .worktrees/s2-3

Tools used: Read, Bash (git diff/show/grep, read-only), Write (this file only). No suites run.

## Findings

[major] crates/vr-ide/src/ui/mod.rs:62,122 (remote_view::render removed) + crates/vr-ide/src/app.rs:1649-1652 + crates/vr-ide/src/remote/mod.rs:236-305 — a connect still runs, but now as an invisible modal that takes every key
Scenario: session.toml holds an `[[ssh]]` entry (restore is S2-4's to drop, still live here) → `restore_places` shows a disconnected section → Enter or a click on its header → `PlaceAction::Reconnect` (commands/explorer.rs:1519/1845/1706) → `lifecycle::reconnect_place` → `remote::reconnect` → `remote::start`. Once the stage is Planning / Progress / Root / Failed, `remote::modal` is true and `route_key` hands every key (ctrl+q too), mouse event and paste to `remote::handle_key`, but the popup that showed the stage, the "Connect as root?" question (`Stage::Root`) and the failure text is deleted. The window looks frozen; a root login is answered blind (Enter = default button); `Stage::Failed` waits for an Esc the user cannot know about. Before S2-3 the same path was visible. This is also the "session restore path that still starts a connect" of SEC-S2-26. `remote_connect_wiring_a_running_connect_takes_keys_mouse_and_paste` now asserts the invisible swallow.
Fix (pick one, leader rules): (a) move S2-4's "drop [[ssh]]/[remote] restore" part into S2-3 (`restore_places` / `old_remote_section_migrates` path stop creating places), so no place exists to reconnect and no connect can start; or (b) merge S2-3 to master only together with S2-4 (one integration merge, no master build between them; D-SSH2-6 already bars a release tag). Not acceptable: a stub notice in `reconnect` (USER-22).

[minor] crates/vr-ide/src/remote/lifecycle.rs:840-860, crates/vr-ide/src/folder_picker.rs:236 — dead code the removal created
Scenario: `release_place_roots` (only caller was the deleted `finish_server_add`) and `folders_of` (only caller was the deleted `remote::browse`) have zero callers, tests included; `Live.server` (places.rs:50-52) is now read only by that dead fn and one wiring test.
Fix: delete `release_place_roots` and `folders_of` (and their now-unused imports); leave `Live.server` to S2-4 or delete with them if nothing else reads it.

[minor] stale mentions of removed items (USER-22)
Scenario: app_workspace.rs:405-406 "an SSH place's Open goes through its own server picker (`PickFor::OpenServerFolder`)"; places.rs:51 "the server folder picker"; lifecycle.rs:841 "(an Open that replaced them) … rider of R28e"; app.rs:1649 and remote/mod.rs:235/244/274/294 "the connect popup" (no popup is drawn any more); welcome.rs:73 "keeps room for three of them" (one action now).
Fix: reword or drop these comments (the popup ones follow the major fix).

[minor] crates/vr-ide/src/place_tests.rs:261-262 — leftover loop shape
Scenario: `let (why, adds) = (PickFor::AddWorkspace, true); { … }` keeps a bare block where the `for` loop was.
Fix: inline the two values and drop the block.

Notes (no finding): `slash::submit` simplification is behaviour-equal for every remaining command (all rows fill `/{c.name} …`). Add Folder / Open with an SSH place active now open `/ws add` / `/ws open` on LOCAL, the same as typing those slash words already did (place_table `Placed`, choice (d)). The two remaining untracked `*.snap.new` files (remote_file link_prompt vi, i18n_view welcome vi 80x24; the 120x40 one is already gone) hold exactly the committed snapshot text and are older than the accepted `.snap`: stale, no test produces them now; delete them. Deleted tests checked for kept behaviour: `~user` on an SSH place stays covered (slash_tests.rs:1410, 1668), hostile `[[ssh]]` entries stay covered (session_tests `qc_s11_hostile_ssh_entries`); the session `valid_entry`/`folder_ok` copies match the deleted `Entry::new`/`folder_ok` rule for rule. A user keymap still naming `remote.connect` gets the `app.unknown_command` warning.

## Files read
- git diff 9c47ae74..d6436151 (all 57 files; source files in full hunks, tests by removed/added fn names plus the small test hunks)
- crates/vr-ide/src/app.rs:1600-1675; remote/mod.rs:225-395; remote/connect.rs:320-335, 679-705; commands/explorer.rs:1690-1710; commands/slash.rs:410-440, 749-755; app_workspace.rs:380-415; places.rs:46-54; remote/lifecycle.rs:836-846; ui/welcome.rs:70-75; commands/terminal.rs:1270-1285
- 9c47ae74: ui/remote_view.rs (stage list), ssh/remote_recent.rs:1-120, remote_connect_ws_tests.rs:389-422, remote_connect_wiring_tests.rs:625-645
- $TEAM_WS: 04_dev_S2-3.md, qa-artifacts/_briefs/{common,S2-3-verify,S2-3-rev,S2-3-continue}.txt, 02_tasks-ssh2.md row S2-3/S2-4, 01_spec-ssh2.md AC-1/AC-14, decisions.md D-SSH2-6..12, 02_threat-model-ssh2.md SEC-S2-26

## Rule check S2-3
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | No command, slash word, palette row, default key, welcome row or menu item names a connect: registry/slash/keymap/welcome/explorer_menu diffs; exact tables slash_tests.rs:62-104, vr-config KNOWN + KEYSET_V2. The remaining reconnect of a restored section is filed under SEC-S2-26 |
| AC-14 | pass | `git grep` over d6436151 for remote.connect/disconnect/retry/forget, ctrl+f1, /remote, remote_recent/remote-recent, the removed i18n keys, HostPick/host_rows/server_picker/record_recent: 0 hits outside docs/remote.md, README.md, .ai-dev-team (ctrl+f12 and `/remote/a` test paths are other names) |
| SEC-S2-26 | fail | Restored `[[ssh]]` section → header Enter/click → `remote::start` still runs, now as an invisible key-swallowing modal (major above) |
| USER-5 | pass | ctrl+f1 gone from defaults/keymap.toml, docs/keymap.md, both KEYSET_V2 tables, legacy_event; one key per command kept |
| USER-22 | fail (minor) | Stale mentions: app_workspace.rs:406 `PickFor::OpenServerFolder`, places.rs:51, lifecycle.rs:841, popup comments; dead `release_place_roots`, `folders_of` |
| GOLDEN | pass | 6 snapshots changed: SSH row and its ctrl+f1 hint gone; the key column narrows to the one face, rows below move up one and the freed row shows the next START hint (ctrl+e at 40x12, ctrl+o under the vi link prompt) — layout consequences only; 7 popup snapshots deleted with the popup |

CHANGES_REQUESTED

## Re-check round 1 (diff d6436151..411bfe01, D-SSH2-13)

Earlier findings:
- Major (invisible connect from a restored section / SEC-S2-26): fixed. session.rs no longer has `ssh`/`remote` fields, `restore_places`, `ssh_sections` or the sanitize migration; serde reads past both tables (new test `legacy_ssh_and_remote_sections_restore_no_place` presses Enter on every row). No path creates an SSH place: `App::add_ssh`/`refill_ssh` are called only from `remote::add_place` (remote/mod.rs:788-789), fed only by a finished connect handover; `remote::start` is called only by `remote::reconnect` (mod.rs:377) ← `lifecycle::reconnect_place` ← an existing place's header; `test_add` is `#[cfg(test)]`; `add_server_place` has callers only in tests and the guard harness; the reload file is a `Session` (no ssh). The developer's S2-4 residual (start/reconnect/modal compiled, unreachable) is confirmed.
- Dead code: fixed (`release_place_roots`, `folders_of` gone; `Live.server` left to S2-4, read by tests only).
- Stale comments: the ones listed are fixed; the round created new ones (below).
- place_tests bare block: fixed. `*.snap.new`: gone, worktree clean.
- Dropped `[remote]` clearing of local fields: no regression — the old remote window always wrote roots/tabs/expanded/terminal folders empty (436d8c76 `remote_snapshot`), so the clearing was only a guard against a hand-written file, whose roots any session file can already name.
- Deleted forget/session tests covered only places that came from a restore (unknown server, old entry, `[[ssh]]` host/install id); no kept, reachable behaviour lost coverage.

New findings:

[major] crates/vr-ide/src/reload_tests.rs:539 — test name says the opposite of what it asserts
Scenario: `reload_of_a_remote_window_lists_its_workspace_to_reconnect` now asserts `app.places.all().is_empty()` ("the old section restores no place").
Fix: rename, e.g. `reload_of_an_old_remote_section_restores_no_place`.

[minor] stale mentions of the dropped restore (USER-22; docs/commands.md is user-facing)
Scenario: docs/commands.md:68-71 "Each SSH place comes back as session restore brings it back: a disconnected `SSH: <target>` section … press Enter on its header"; place_table.rs:38 "a remote window comes back as its session restore does"; places.rs:39 "restored from a session (SEC-S5)"; remote/mod.rs:359-362 "(restored from a session) … plan ssh-ws §2 Restore, D118-4"; remote/forget.rs:4 "its `[[ssh]]` session entry (the session is written at once)".
Fix: drop the docs sentence (the reload reopens LOCAL only) and reword the four comments (forget.rs/mod.rs ones may go with S2-4 if the leader prefers, the docs line and place_table comment are S2-3's files).

## Files read (round 1)
- git diff d6436151..411bfe01 (all 15 files); 04_dev_S2-3.md "Fix round 1"; decisions.md D-SSH2-13
- places.rs:425-455 and grep of every place-creating call; reload_tests.rs:535-552; docs/commands.md:64-74; 436d8c76:session.rs (old `[remote]` writer)

## Rule check S2-3
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | Unchanged from round 0; no new entry point |
| AC-14 | pass | No removed command/key/i18n name reintroduced (round diff only deletes and rewords) |
| SEC-S2-26 | pass | No restore path, legacy section, command or key creates an SSH place or starts `remote::start`; only creator is a finished connect, which needs an existing place (call chain above) |
| USER-5 | pass | Keymap files untouched this round |
| USER-22 | fail (minor) | docs/commands.md:68-71 and four comments still describe the dropped restore |
| GOLDEN | pass | No snapshot changed this round; leftover `.snap.new` files removed |

CHANGES_REQUESTED
