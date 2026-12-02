# SSH workspace design — revision 2 (row S0 of 02_plan-p4.md). Rev 1 reviewed in review_S0.md (CHANGES_REQUESTED); rev 2 answers B1–B4, M1–M7, m1–m5 with the leader decisions of D122. Status: rev 2.2 — APPROVED (review_S0.md re-check round 2; m7, m8 applied by the leader).

Spec: 01_spec-p4.md Track S. Decisions: D118-4, D119-1, D119-2, D122.

## Rev 2 changes
- B1: recovery prefix and workspace from each document's `View.place`; `event_loop.rs:105/120` joins S4; tests in §5/§6.
- B2: `LocalPath` newtype, only `At::local()` creates it; local path-taking `Document` I/O and `LocalFs` take it; `Backing::External` stays as second guard; audit PATTERNS gain `.save()`, `Document::save`, `DiskVersion::of_path`; sweep step `save_all_with_focus_on_other_place`; `config_file_changed` LOCAL docs only.
- B3: `/ssh` `active_base` (`commands/ssh.rs:330`) uses the active doc only when its place is LOCAL; ssh.rs joins S9.
- B4: S2 after F1; S9 after F1 and M9; S8a/S8b after P4-2a, P4-2b, P4-3, M6b, M8, and S8a rewrites P4-2a's AC-T11 test; i18n merge route (§6).
- M1: S2 restructures `MARKED`; later rows touch only their own lines, the leader merges.
- M2: results and jobs carry the `At` they were made with; `ui/search_panel.rs` → S7, `ui/tabs.rs` → S4.
- M3: paste/cut/move across places refused with one notice; a typed path goes to its document's place.
- M4: S10a…S13b land on `team/ssh-ws`; master gets one merge after S13a passes.
- M5/M7: S13 → S13a (sweep, audit) + S13b (`Root.path` private, `&Path` `Document` API deleted); stragglers moved to their owning rows; S8 → S8a + S8b.
- M6: a named test for every AC-S and blocker SEC-S (§5, §6).
- m1–m5: rules in §2; line refs fixed (`search_roots` search.rs:597, `TermTab.remote` terminal.rs:119); `vr-term/src/types.rs:170` into S12.

## 1. Model
**Types (`crates/vr-core/src/place.rs`, new; re-exported by vr-fs)**
- `PlaceId(u32)`, `LOCAL = 0`; SSH ids from a counter in `Places`, never reused.
- `At { place, path }`: no `AsRef<Path>`/`Deref`/`Into<PathBuf>`; `At::local() -> Option<LocalPath>` (LOCAL only); `at.on(id) -> Option<&Path>` for `PlaceFs` only; `display()` sanitized.
- `LocalPath(PathBuf)`: constructor private to the module (only `At::local()`); implements `AsRef<Path>`.
- compile_fail doctests: `&At` not usable as `&Path`; `LocalPath` not constructible outside; `Document::open` does not accept `&Path`.

**`Document` local I/O (vr-core `document.rs`)**: `open` (:424), `save_as` (:571), `save_as_seen`, `DiskVersion::of_path` (:1005) take `&LocalPath`. `save`, `reload`, `check_disk` act on the document's own path and work only for `Backing::LocalDisk` (created only by `open(&LocalPath)`). Server docs are `Backing::External`; every local disk method returns `NotLocal` with no I/O (document.rs:515) — second guard. S1 adds the typed variants beside the old; S13b deletes the `&Path` versions.

**`PlaceFs` (vr-fs `place.rs`)**: `enum PlaceFs { Local(Arc<LocalFs>), Remote(PlaceId, RemoteFs) }`; every method takes `&At`; foreign place → `Unsupported`, no I/O; returned paths are `At` of its own place; `LocalFs` methods take `LocalPath`; `set_mismatch_trap(true)` panics (guard tests).

**Window state (`crates/vr-ide/src/places.rs`, new)**
- `Places { local, ssh: Vec<SshWorkspace>, last: PlaceId }`.
- `SshWorkspace { id, target (validated), state: Live{remote, server, link, life} | Disconnected{gave_up}, ws: Workspace (place = id), login_tab (hidden, owned), main_tab serial, git: GitState, watch (set + receiver), remote_tools, install_id, expanded, missing: Vec<PathBuf> }` (server paths only).
- `App.workspace` is LOCAL only; local-only features see only it.
- `Workspace.place`; `RootId {place, n}`; `Root::at()`, `Root::local()`; S13b makes `Root.path` private.
- `View.place` = document's place. `TermTab.remote` (terminal.rs:119) → `place` + `role: Plain | SshMain(id)`. AI session place from `tab.place`.
- Keyed by `At`: explorer maps (`expanded`, `children`, `pending`, `selected`, `copied`), git marks/blame, document lookup, watch events (one receiver per place), recovery entries.
- Results and jobs (search rows/preview, git entries, completion lists, `place_jobs`) store the `At` they were created with; never re-resolved through `active_place()`.

**`App::active_place()` (code)**
| Focus | Active place |
|---|---|
| Terminal | the active tab's place |
| AI | the active session's place (picker: `last`) |
| Explorer | the cursor row's section |
| Anything else | the active document's `View.place` |
| No document | `last` (set by each case above; starts LOCAL) |

Commands that act on an object use that object's place, never `active_place()`: save, Save all, close, reload, open result, paste.
- Paste across places: when `copied`'s place differs from the destination's, refused with one notice (`explorer.cross_place`) before any I/O.
- Typed paths (`file.open`, `save_as`): the active document's place, else `active_place()`.

**Library crates**: `vr_core::fence` deleted with every call — vr-core `document.rs`, `watch.rs`, `safe_replace.rs`; vr-fs `ops.rs:107`, `tree.rs:99–101`, `place.rs:249`, `file_index.rs:260`; vr-git `exec.rs:59/98`, `cmd.rs:431/613`; vr-search `project.rs:141/224`, `replace.rs:152/164/302`; vr-term `terminal.rs:337`, `types.rs:170` (`TermError::Fenced`). Kept: `..` refusal in `tree.rs`, root containment in `replace.rs` (always applied). The five `tests/fence.rs` deleted; non-fence cases move to `vr-fs/tests/place.rs` and `vr-search/tests/racing_writer.rs`.

## 2. Lifecycle
**Connect**: flow unchanged (`remote.connect`, `/remote`, welcome → visible login → install → folder picker). `poll_handover` (`remote/mod.rs:674`) calls `places::add_ssh`: (1) add `SshWorkspace` + explorer section `SSH: <target>`; (2) move the login tab into `login_tab`; (3) git, watcher, `lifecycle::attach(id)`; (4) recent list; (5) spawn server PTY tab `SSH: <host>` (role `SshMain`) in the first folder, active. `reconnect_of: id` refills an existing section.

**Close**: closing the SSH tab (`close_tab_asking`, terminal.rs:591, checks `role` first) or the section's x → `close_place_asking(id)`; asks only with unsaved server files, other running server terminals or running AI sessions of that place. `disconnect_place(id)`: (1) close that place's editors (recovery), terminals, AI; (2) stop supervisor, `remote.shutdown`; (3) `ssh -O exit` when vr-ide owns the master; (4) `login_tab.close_later()` — all on a worker, each bounded by `CLOSE_WAIT`; (5) drop the section.
- m1: with the user's own ControlPath (`control.rs:131`, `owned() == false`) no `-O exit`; only vr-ide's login process ends, the user's master stays. AC-S3/SEC-S4 exempt this case and test it separately.
- An exited SSH tab stays; Enter restarts it on the server. Quit asks once, counting every place.

**Drop**: supervisor reconnects by itself (D32); only that place's tabs and header show it. Give-up → `(disconnected)`, documents and held saves kept. Click/Enter → `lifecycle::retry(id)` while a `Remote` exists, else a new connect with `reconnect_of`; SEC-R16 before any held save.
- m3: a `reopen_login` that meets a running connect (`remote/mod.rs:525`) is queued in `places.pending_login` and run by code when that connect ends, either outcome.
- m5: away mode sends nothing to sessions of a place that is not Live; lists them as "waiting for reconnect"; resumes when Live again.

**Restore (`--session`)**: each `[[ssh]]` → disconnected section, nothing spawned; Enter/click → normal visible login with saved folders, then the SSH tab (D118-4).
- m2: a saved folder missing on the server shows as `name (missing)`, never created; other folders open. All missing → all shown missing, SSH tab starts in the server home.

**Session format**
```toml
[[ssh]]
target = "bob@devbox"
folders = ["/home/bob/p"]
expanded = ["/home/bob/p/src"]
```
≤ 8 entries, each checked by `remote_recent::Entry::new`; `expanded` outside its folders dropped; no server file tabs or server terminals kept. Migration: old `[remote]{host, folders}` read as one entry; skipped on serialize.

**Recovery (B1)**: `event_loop.rs:105/120` and `app.rs:1509` call `recovery::publish_at` / `write_docs_at` once per place with that place's documents; LOCAL no prefix, SSH `place_prefix(host, install_id)`; `recovery_place()` → `recovery_place_of(id)`.

## 3. Routing table
| Site | New owner / shape |
|---|---|
| `place.rs:166/171/182/191` (`fs`, `remote`, `remote_target`, `server_fs`) | `places.fs(id)`; `places.ssh(id)?.{remote, target, server}` |
| `place.rs:200/234` (`become_remote`/`become_local`) | deleted; `add_ssh` / `disconnect_place` |
| `place.rs:287` (`place_allows`) | `active_place()` |
| `explorer.rs:167/196/608` (`ExplorerFs`, `attach`), `:576`, `:1153`, `:1375`, `:1561`, `:1677–1730` (paste), `:2017`, `:2333`, `:2369`, `:2463` | each section its own `PlaceFs`; rows carry `At`; cross-place paste refused |
| `git.rs:544` (`reset_place`), `:575` (`sync_place`), `:569` | `App.git` for LOCAL + `SshWorkspace.git` |
| `search.rs:593` (`remote.search`), `:597` (`search_roots`), `:292`, `:658`, `:791`, `:900`, `:2023`; `ui/search_panel.rs:17` | scope = active place at start; rows store `At`; panel labels rows by their place |
| `app.rs:2168` (`file_list`) | file list of the active place; entries store `At` |
| `terminal.rs:119` (`remote`), `:571`, `:915`, `:925`, `:933`, `:954`, `:1026`, `:1139`, `:1218`, `:2108` | `tab.place` / `active_place()`; `spawn_remote(place, dir)` |
| `ai/mod.rs` (625…1898), `remote.rs:159/173/326`, `picker.rs:155/411`, `restore.rs`, `switch.rs:464`, `ui/ai_view.rs:237/860/929` | place at start, then `tab.place` (S8a) |
| `away.rs:527/940/1205`, `auto_clear.rs:469/498/755`, `limits.rs:1552`, `tab_menu.rs:207`, `board_tab.rs:222/270`, `team_start.rs:386`, `orch/runtime.rs:1176` | session's own place; team refused while active place is SSH (S8b) |
| `lifecycle.rs:223` (`title_tag`), `app.rs:482` | deleted |
| `lifecycle.rs:251` (`segment`), `ui/status_bar.rs:290` | segment for the active place; disk flags from the doc's place |
| `ui/tabs.rs:136` | label from the tab's own place |
| `place_table.rs:13`, `:29` | `Placed`/`LocalOnly` (refused while active place is SSH); PLAIN_SSH → `Any` |
| `commands/ssh.rs:330` (`active_base`) | active doc only when LOCAL; else LOCAL primary root or home |
| `ui/welcome.rs:71`, `welcome_accounts.rs:61`, `app.rs:1410` | both entries always shown; disk usage LOCAL only |
| `commands/remote.rs:54` (`already`) | refuses a target with a live/connecting section; a disconnected one reconnects; `mod.rs:135` busy kept |
| `remote/mod.rs:55/57/59/61`, `:525/549/578` | into `SshWorkspace`; `pending_login` queue |
| `lifecycle.rs:651/669/682` | per place id |
| `session.rs:462/521/1096/1198/1207` | `[[ssh]]` |
| `app.rs:504/644/682/727` | one watcher per place |
| `app.rs:836/871/909/1509/2031/2075`, `event_loop.rs:105/120` | `View.place` |
| `commands/file.rs:68–90…744`, `place_jobs.rs:228…1169` | doc's or job's place; `config_file_changed` LOCAL only |
| `completion.rs:294/434/534`, `slash.rs:709/731/787/809/822/1033` | active place's `PlaceFs`; `~` = that place's home |
| `app_workspace.rs:270–1015`, `commands/workspace.rs:121/145` | Add Folder in an SSH place → server picker; `/ws` LOCAL |
| `commands/team.rs:58`, `config_reload.rs:65`, `reload.rs:196/261` | team refused while SSH active; others LOCAL only |

## 4. Removal and tests
- Removed: `PlaceSlot`, `Place`, `FENCE_ENABLED`, `fence_allowed`, `BecomeRemoteError`, `become_*`, `place_leftovers`, `reset_place`, `remote::reset`, `title_tag`, `ExplorerFs`, `recovery_place`, `App::fs/remote/remote_target/server_fs/is_remote`, `vr_core::fence`.
- Rewritten (via `places::test_add`): `remote_{ai,explorer,terminal,git,search,file,connect,connect_ws,connect_wiring,lifecycle}_tests`, `ai_away_tests`, `auto_clear_tests`, `team_native_tests`, `welcome_tests`, `reload_tests:557`, `session_tests`.
- Deleted: become/fence cases of `place_tests`, the five library `fence.rs`, "window becomes local" cases.
- Proof (`tests/remote_guard.rs`), mixed window: LOCAL root `L` also on the server with a `SERVER-ONLY` canary; SSH root `D` also local as a `LOCAL-ONLY` decoy. Every command, slash command, explorer action, save, terminal and AI start runs with SSH active and with LOCAL active, mismatch trap on. Checks: decoy unchanged; server `L` unchanged by LOCAL steps; no local program but ssh and curl; no canary in the other place's frames. Extra steps: `save_all_with_focus_on_other_place`, `ssh_base_with_server_doc_active`, `open_result_after_focus_change`, `paste_across_places_refused`.
- Audit (`place_audit_tests.rs`): marker `fenced` → `local` (path from `LocalPath` or the LOCAL workspace); PATTERNS gain `.save()`, `Document::save`, `save_as`, `DiskVersion::of_path`, `LocalPath`, `.on(` (allowed only in vr-fs).

## 5. Threat-model delta
SEC-R8 → one place per root, typed. SEC-R9 covers `[[ssh]]` and per-place recovery. SEC-R17 stricter (restore never connects). SEC-R24 per place.
- SEC-S1 place confusion (blocker): `At`, `LocalPath`, `PlaceFs`, `Backing::External`. Tests: `vr-fs/tests/place.rs::placefs_refuses_foreign_at`, vr-core `place.rs` compile_fail doctests, `remote_guard::mixed_window_sweep`, `remote_guard::save_all_with_focus_on_other_place`.
- SEC-S2 cross-place keys (blocker): `recovery::tests::recovery_same_path_two_places_two_files`, `recovery::tests::recovery_server_buffer_named_with_place_prefix`, `explorer_tests::same_path_two_sections_separate_state`, `remote_file_tests::same_path_two_places_two_tabs_saves_each_place`.
- SEC-S3 local-only features (blocker): `place_tests::local_only_refused_when_ssh_active`.
- SEC-S4 lifetime (blocker; user ControlPath exempt, m1): `remote_lifecycle_tests::disconnect_one_of_two_hosts_leaves_other` (shim counts processes and `-O exit`), `remote_lifecycle_tests::user_controlpath_no_o_exit`.
- SEC-S5 restore: `session_tests::ssh_restored_disconnected_no_spawn` (spy: no local access).
- SEC-S6 spawn cwd (blocker): `remote_guard::spawn_cwd_per_place`, `ssh_tests::ssh_base_ignores_server_doc`.
- SEC-S7 master isolation: `remote_connect_tests::same_target_twice_refused`, `remote_lifecycle_tests::disconnect_one_of_two_hosts_leaves_other`.
- SEC-S8 displayed names: `explorer_tests::section_header_validated_target_only`.
- SEC-S9 defence in depth lost (blocker for the master merge): audit, trap and sweep must pass on `team/ssh-ws` before the merge (M4).
- Other rules: `search_tests::result_opens_in_its_place_after_focus_change`, `explorer_tests::paste_across_places_refused`, `remote_lifecycle_tests::reopen_login_queued_behind_connect`, `session_tests::missing_server_folder_shown_missing`, `ai_away_tests::away_skips_place_not_live`.

## 6. Rows
**Merge routes**
- i18n: each row lists its keys in its notes; the leader merges them into `en.toml`/`vi.toml`; no row edits those files.
- `MARKED` table: S2 restructures (`fenced` → `local`); later rows add/edit only lines for their own files; the leader merges.
- Branches: S1–S9 go to master and must be behaviour-neutral there (re-check B5): `place_allows` keeps deciding by `is_remote()` until S10a (S2 adds `active_place()` but does not route `place_allows` through it; `become_remote` also sets `places.last` to the remote place); `tests/remote_guard.rs` and `place_tests` stay unchanged and green on master after every row S1–S9; rewritten `remote_*_tests` keep their old-remote-window cases until S10a. New test in S2: `place_tests::old_remote_window_still_refuses_local_only`. `recovery_place_of` (app.rs:1509) belongs to S2; S4 calls it.
- Integration branch: S10a–S13b land on `team/ssh-ws`, each after review and QC; master gets one merge after S13a passes; no install and no `/reload` from that branch before. S10a stops arming the fence and switches `place_allows` to `active_place()`.
- Sync rule (re-check M8, code-like rule for the leader): merge master into `team/ssh-ws` right before S10a starts and right before S13a starts; merge `team/ssh-ws` into master only when master has not moved since the last sync — otherwise sync again and rerun S13a's sweep first.
- Exclusion pairs instead of order (re-check M9): S8a ∥ M8, S8b ∥ M6b, S9 ∥ M9 never run at the same time; whichever starts second merges master in first. They no longer depend on each other. Critical path: S1 → S2 → {S3…S9} → S10a → {S10b, S11, S12} → S13a → S13b → merge → S14; Track T path P4-1 → P4-2a → P4-2b → P4-3 gates S8a.
- README: S14 after P4-4.
- S13b file list: the S13a developer writes the exact list of files and call sites of the `&Path` `Document` API still in use (about 15 files) into its notes before S13b starts; S13b's brief carries that list.

**Rows** (vr-ide crate prefix omitted)
| ID | Size | Files | Depends | Tests (AC) |
|---|---|---|---|---|
| S1 | M | vr-core/src/{place.rs, lib.rs, document.rs (typed variants)}; vr-fs/src/{place.rs, lib.rs}; vr-fs/tests/place.rs; workspace.rs, workspace_tests.rs | — | `placefs_refuses_foreign_at`, doctests (S2) |
| S2 | L | places.rs, place.rs, app.rs, app_workspace.rs, lib.rs, place_tests.rs, remote/lifecycle.rs (wrappers), place_audit_tests.rs (`MARKED` restructure) | S1, F1 | `local_only_refused_when_ssh_active` (S2) |
| S3 | L | commands/{explorer, explorer_menu}.rs, ui/explorer.rs, explorer_tests.rs, explorer_menu_tests.rs, remote_explorer_tests.rs, snapshots | S2 | `same_path_two_sections_separate_state`, `paste_across_places_refused`, `section_header_validated_target_only`, `ssh_section_snapshots` (S1, S3, S5, S6) |
| S4 | M | commands/file.rs, place_jobs.rs, recovery.rs, event_loop.rs, ui/status_bar.rs, ui/tabs.rs, remote_file_tests.rs | S2 | also: "new file on the server" creates a server-side untitled document (Save As of a local untitled buffer to a server is refused by S1's PlaceFs); two `recovery_*` tests, `same_path_two_places_two_tabs_saves_each_place` (S2) |
| S5 | M | commands/terminal.rs, reload.rs, reload_tests.rs, terminal_tests.rs, remote_terminal_tests.rs | S2, F1 | `new_terminal_in_ssh_place_starts_on_server` (S1) |
| S6 | L | git.rs, git_tests.rs, remote_git_tests.rs | S2 | `git_scopes_to_active_place` (S2) |
| S7 | M | commands/search.rs, ui/search_panel.rs, search_tests.rs, remote_search_tests.rs | S2 | `result_opens_in_its_place_after_focus_change` (S2) |
| S8a | L | ai/{mod, picker, remote, restore, switch}.rs, ui/ai_view.rs, remote_ai_tests.rs, P4-2a's AC-T11 test (rewritten) | S2, P4-2a, P4-2b, P4-3; never concurrent with M8 | `ai_starts_in_session_place` (S2) |
| S8b | M | ai/{away, auto_clear, limits, tab_menu, board_tab, team_start}.rs, orch/runtime.rs, ai_away_tests.rs, ai/auto_clear_tests.rs, ai/team_native_tests.rs | S8a; never concurrent with M6b | `away_skips_place_not_live`, `team_refused_when_ssh_active` |
| S9 | M | place_table.rs, commands/{slash, completion, workspace, team, app, ssh}.rs, config_reload.rs, ui/{welcome, welcome_accounts}.rs, ui/tests/welcome_tests.rs, slash_tests.rs, ssh_tests.rs | S2, F1; never concurrent with M9 | `ssh_base_ignores_server_doc` (S2) |
| S10a | L | remote/{mod, connect}.rs, place.rs, places.rs, app.rs (title), app_workspace.rs, commands/remote.rs, remote_connect_tests.rs (:418), remote_connect_ws_tests.rs, remote_connect_wiring_tests.rs, tests/remote_guard.rs (harness only); plus deleting the kept old-remote-window cases in place_tests.rs and remote_{explorer,file,terminal,git,search,ai}_tests (and `old_remote_window_still_refuses_local_only`) when `become_remote` goes (re-check m7) | S3–S9 | (builds the server place with `PlaceFs::remote(id, Arc::new(remote_fs))`, S1 API) | `connect_adds_section_and_ssh_tab_keeps_local`, `same_target_twice_refused` (S1, S4) |
| S10b | M | remote/lifecycle.rs, commands/terminal.rs (close hook), ui/status_bar.rs (segment), commands/app.rs (quit counts every place, from S9), remote_lifecycle_tests.rs | S10a, S4, S5 | `close_ssh_tab_disconnects_place_only`, `disconnect_one_of_two_hosts_leaves_other`, `drop_shows_only_in_own_tabs`, `user_controlpath_no_o_exit`, `reopen_login_queued_behind_connect` (S3, S4) |
| S11 | M | session.rs, session_tests.rs, session_view_tests.rs | S10a | `ssh_restored_disconnected_no_spawn`, `ssh_enter_reconnects_reopens_folders_and_tab`, `old_remote_section_migrates`, `missing_server_folder_shown_missing` (S5) |
| S12 | M | vr-core/src/{fence.rs (deleted), lib.rs, document.rs, watch.rs, safe_replace.rs}; vr-fs/src/{ops, tree, place, file_index}.rs; vr-git/src/{exec, cmd}.rs; vr-search/src/{project, replace}.rs; vr-term/src/{terminal, types}.rs; five `tests/fence.rs` (deleted, cases ported) | S10a | crate suites (S2) |
| S13a | L | tests/remote_guard.rs (mixed sweep), place_audit_tests.rs (PATTERNS) | S10b, S11, S12 | `mixed_window_sweep`, `save_all_with_focus_on_other_place`, `spawn_cwd_per_place` (S2, S3) |
| S13b | M | workspace.rs (`Root.path` private), vr-core/src/document.rs (`&Path` I/O deleted), compile fixes inside files already owned (no new files) | S13a | build + all suites |
| S14 | S | docs/remote.md, README, 02_threat-model-remote.md (SEC-S1..S9), design QA 120x40 / 80x24, light/dark, window/`--tui` | S13b, P4-4 | (S6) |

**Waves**: 1. S1 → 2. S2 (after F1) → 3. S3, S4, S5, S6, S7, S9 in parallel; S8a (after P4-2a, P4-2b, P4-3; not while M8 runs) → S8b (not while M6b runs); S9 not while M9 runs → 4. on `team/ssh-ws`: S10a → 5. S10b, S11, S12 → 6. S13a, S13b → 7. merge to master, S14.

Critical files: crates/vr-ide/src/place.rs, remote/mod.rs, remote/lifecycle.rs, commands/explorer.rs, crates/vr-core/src/document.rs.

## Addendum (D126) — row S15
| ID | Size | Files | Depends | Tests (AC) |
|---|---|---|---|---|
| S15 | M | remote/forget.rs (new), commands/remote.rs (command + section menu entry), ssh/remote_recent.rs and commands/ssh.rs recent removal, session.rs entry removal, recovery.rs per-place purge, vr-remote helper uninstall call | S10b, S11 (on `team/ssh-ws`) | `forget_removes_every_vr_ide_record_of_the_target`, `forget_leaves_dot_ssh_untouched`, `forget_asks_before_dropping_recovery`, `forget_live_place_disconnects_first_and_removes_helper` (AC-S7) |

## Notes carried from S3 (leader)
- S10a: route explorer file commands per place (open, new, rename, move, delete, search-in-folder; `DialogAction` in dialog.rs and `open_path` in file.rs carry no place yet — until then an SSH section allows browsing, copy and cut only); switch the main tree from `ExplorerFs` to `places.local` (remote_lifecycle_tests checks `explorer.fs`); feed each section's tree from the per-place watch receiver (late-listing announcement).
- S13a: `list_on` in commands/explorer.rs calls `At::on(place)` once inside vr-ide — mark or move it, since PATTERNS allow `.on(` only in vr-fs.
- S7: `commands/search.rs:953` active_workspace_folder must also check `row.place == app.explorer.place` (SEC-S2). S9: `commands/workspace.rs:72` remove_folder the same.
- From S4 (leader): S10a also takes the app.rs integration points — app.rs:932 open_path (match place+path, call place_jobs::open_at), :973 add_doc (take the place, no remember_recent for non-LOCAL), :1023 rewatch (watcher_of(place)), :1597 keep_discarded (place_jobs::workspace_of), :2101 recheck (recheck_at with the event's place); dialog.rs DialogAction::OpenOutside carries no place; explorer.rs note_written should take an At. S7: search results open through place_jobs::open_at with the row's place.
- From S3 fix round 1 (leader): S10a/S10b lifecycle (add_ssh, disconnect_place, close, supervisor give-up) must call explorer::sync_places.
- From S8b (leader): S10a takes `agent_tab::show` (Team: Show Agent) refused while an SSH place is active, like the board; window-level SEC-R19 checks still on `is_remote()` move to places when the old window goes.
- From S8a review (leader): S10a takes `remote::open_tool` on a disconnected place (clear `then`, return the "not connected" failure at once), `rebuild_picker` (ai/mod.rs:2260) and `app_workspace.rs:612` rebuilding with `Picker::build_in(app, old.place, …)`, `PendingAdd` keeping its place, and `add_folder_picked`/`roots_changed` deciding by place, not `is_remote()`; the per-place server folder picker replaces the `ai_place.add_folder_in_section` notice.
- From S9 review (leader): S10a takes the plain SSH tab rule (PLAIN_SSH → `Any`, place_tests), config_reload per place at the app.rs callers (:1034, :1091, :2074), the welcome old-window hiding removal, and Add Folder/Open picker per place (app_workspace.rs); S10b takes the quit count of every place (commands/app.rs).
- From S5 review (leader): S13a must also mark/move `At::on(place)` in commands/terminal.rs:1361 (spawn_remote); S8a removes the UNNAMED_SERVER sentinel (places.rs:179-181, terminal.rs:116) when AI sessions get their own place.
- From S10a re-check (leader): S10b adds a LoginNeeded test and makes reconnect_of reuse a dropped place, so a shared user ControlPath cannot leave two live places on one target.
- From S10a2 (leader): S10b and S11 rebuild per place the ~33 old-window lifecycle cases deleted in S10a2 (table in 04_dev_S10a2.md), and build the per-place remote.disconnect (a stub on team/ssh-ws after S10a2).
- S10a3 acceptance (leader, D159): un-ignore every test tagged #[ignore = "S10a3 (D151): ..."] (12 cases in remote_explorer_tests.rs and remote_file_tests.rs, names in 04_dev_S10a2.md); S10a3 QC counts `grep -rn "ignore = \"S10a3" crates/` and fails on any hit left.
- S11 acceptance (leader, D162): un-ignore remote_guard_session_saves_the_server_folder_in_remote (per-place [remote] session save) and pass it; S10a3 also un-ignores remote_guard_explorer_actions_reach_the_server_only and remote_guard_home_overlap_explorer_commands (D162).
