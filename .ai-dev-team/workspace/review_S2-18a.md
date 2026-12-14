# Review S2-18a — Restore (code + security)

Diff: `git -C .worktrees/s2-18a diff 4ef28d59 bd650bdd` (session.rs, session_tests.rs).

## Findings

[major] crates/vr-ide/src/session.rs:1152-1159, 1175, 1223, 1303 — AC-12: the open ids and folders of an entry that failed at load, or of every entry when the store is refused, are dropped at the first save
Scenario: the user hand-edits `connections.toml` and leaves one entry invalid (e.g. a bad port), or the store is refused (wrong mode, a link, too large), then starts `vr-ide --session`. `load_saved_connections` puts only the `e.conn.ok()` entries into the registry, or returns 0 and loads nothing on `Err(Refused)`. `remember_open` keeps only ids found in the registry, and `ssh_snapshot` iterates the registry only. So the `[ssh_conn]` ids and folders of those entries are not kept, and `save_on_quit` (or the first tick save after `SAVE_DELAY`) writes the session without them. The user fixes the store and restarts: the folders are lost and nothing says so. Only an entry *removed* from a store that loaded should be dropped (the brief's failure case); an entry that is still listed but invalid, or a store that could not be read, is not "removed".
Fix: have `load_saved_connections` return the ids the store lists (`list.entries.iter().map(|e| e.id)`, failed entries included) or `None` when it refused. Then: `remember_open` drops an id only when the store loaded and does not list it; `follow_ssh`'s `known` uses that set (or the registry plus the ids remembered as listed), not the registry alone; `ssh_snapshot` also writes each id in `mem.open` that has no registry row, with its remembered folders. Add a test: an invalid entry and a refused store each keep `[ssh_conn]` through a restart.

[major] crates/vr-ide/src/session.rs:1265 — no test covers the start-folder limit in `give_back` (failure case: "a path from the session used outside the server start folder")
Scenario: the notes say "covered by the sanitize/path filter, no separate test". But sanitize checks only that a path is plain and absolute. The only guard against `/etc` or `/home/other` from a session file is `.filter(|d| roots.iter().any(|r| d.starts_with(r)))`. Every test folder is under `ROOT`, so deleting that line leaves all 11 tests green. A changed, security-relevant behavior that no test covers.
Fix: in `ssh_conn_restore`, add a test: session `[ssh_conn.expanded]` for `web` = [`/etc`, `/home/user`, `{ROOT}`, `{ROOT}/src`]; after `connect_fake` + one pass, `section_expanded == [ROOT/src]` (ROOT itself stays the root row). Also check the snapshot does not write `/etc`.

[minor] crates/vr-ide/src/session.rs (`show_ssh_at_start`) — until S2-19 merges, A11 shows a focused explorer that is empty in production
Scenario: `vr-ide --session` with no folder and one saved connection: the explorer opens and takes the keys, but no production code calls `Explorer::set_ssh`, so it shows no SSH header and no rows. This is a deliberate split (deviation 3). It is filed so the merge order is decided on purpose. Cost of each option: (a) merge S2-19 before any release: no code change; (b) skip the focus and visibility in `show_ssh_at_start` until a view is set: one condition, but S2-19 then has to put it back.

## Judged deviations
- The store loaded into the registry by `session::restore`: correct. It is a plain file read (`Store::read`: O_NOFOLLOW, mode check, size cap). `set_entries`/`ConnView::new` reach no keyring or ssh code. It runs only in `--session`/reload windows (`main.rs:177`, after `App::load_workspace` set `state_dir`).
- A refused store counts as no saved connection for A11: correct for A11. The same choice causes finding 1 for `[ssh_conn]`.
- Session input checks against a hostile file: ids are 32 lower-case hex (`ConnId::from_str`), kept once each, at most 128. `expanded` keys are kept only for open ids, paths are plain absolute UTF-8, at most 256 each, and the file is capped at 1 MiB (`MAX_BYTES`). `sanitize` runs on both load paths (l.260, l.321). `Path::starts_with` compares whole components, so `/home/user/project-ab` does not pass for `/home/user/project-a`. Folders whose root is missing are not given back, which matches AC-S5. No injection sink: the paths go only to the section tree's non-blocking listing on the user's own connection.
- An older file with no `[ssh_conn]` loads (`#[serde(default)]`) and writes no section (test). A removed entry is dropped silently (test).

## Files read
- crates/vr-ide/src/session.rs (diff, l.886-960, helpers l.1585-1592)
- crates/vr-ide/src/session_tests.rs (diff)
- crates/vr-ide/src/ssh_conn/registry.rs l.126-141, 396-421, 1490-1562
- crates/vr-ide/src/ssh_conn/store.rs l.208-236, 338-340, 453-493
- crates/vr-ide/src/ssh_conn/model.rs l.93-118
- crates/vr-ide/src/ssh_conn/lifecycle.rs (grep first_pass)
- crates/vr-ide/src/commands/explorer.rs l.840-888, 1205-1366
- crates/vr-ide/src/main.rs l.150-185; app.rs l.480-495
- $TEAM_WS/04_dev_S2-18a.md, briefs, threat model SEC-S2-23, spec AC-12, decisions D-SSH2-45, user-rules USER-13

## Rule check S2-18a
| Rule | Result | Evidence |
|---|---|---|
| AC-12 | fail | Main path works: restored rows are Idle; folders come back once on connect (`restored_folders_come_back_when_the_connection_connects`, `..._saved_again_until_they_connect`, A10 test). Edge fails: an invalid entry or a refused store loses `[ssh_conn]` on the next save (finding 1). |
| SEC-S2-2 | pass | `SshConnSection { open: Vec<String>, expanded: BTreeMap<String, Vec<PathBuf>> }` holds ids and server paths only; `SshMemory` the same; test `the_session_keeps_connection_ids_and_server_folders_only` greps for name, host, user and secret words. |
| SEC-S2-23 | pass | restore → `Store::load` (file read) + `set_entries` (no secret or backend call) + `show_ssh_at_start` (local `ensure_loaded`; no SSH place exists at start). `follow_ssh` acts only on places that already exist. Spy test: 0 backend and 0 keyring calls over 20 passes, then > 0 after a user connect; mutation red recorded in the notes. The pending-delete keyring retry is moved to S2-19 (D-SSH2-45). |
| USER-13 | pass | Code decides the restore state (Idle), which folders come back (below the start folder, once per place), what is pruned and saved, and the A11 visibility, focus and cursor. Nothing is left to the model or the user. |
| REAL | pass | Rows come from the real store via the registry; no placeholder data. The empty A11 explorer before S2-19 is finding 3. |
| USER-21 | pass | Test data: host.example, 192.0.2.10, /home/user, project-a, and the UI-spec names web-prod, lab, db-backup. |
| BASE-3 | pass | Notes: red 9 failed for the right reason (2 passing are the "unchanged" A11 cases), then green 39/0. Mutation red recorded. |

Round 0 verdict: CHANGES_REQUESTED

## Re-check fix round 1 (3699e28f)

Diff read: `git diff bd650bdd 3699e28f` (session.rs +97/-24, session_tests.rs +101), and the notes' "## Fix round 1" / "## New states (round 1)". No suites run.

### Earlier findings
- Finding 1 (major, AC-12): **fixed**.
  - `load_saved_connections` (session.rs ~l.1180) sets `SshMemory.store`: `Loaded { failed }` with the ids of entries that failed at load, or `Unread` when the store is refused or there is no state folder.
  - `remember_open` and `follow_ssh`'s `known` keep an id when the registry has it or `StoreSeen::holds` it. An id is dropped only when a store that loaded no longer lists it, so `a_connection_removed_meanwhile_is_dropped_silently` still holds by construction.
  - `ssh_snapshot` writes the registry ids, then the `mem.open` ids that have no registry row. `listed` filters those out, so no id is written twice; a held id's folders come through the `None if open.contains` arm.
  - Bound: in both store states, registry ids plus held ids stay at or below 128 (`Unread` leaves the registry empty; a loaded store is capped at `MAX_ENTRIES` in total). `open.truncate(MAX_SSH_OPEN)` still applies, and `sanitize` on load drops any `expanded` key that is not open.
  - Tests: `a_connection_that_failed_to_load_keeps_its_session_lines` (port 70000) and `a_refused_store_keeps_every_session_line_until_it_loads_again` (mode 0666). Each covers save, store fixed, restart and connect, and checks the folder comes back. Red on the old session.rs is recorded with the right diff (web dropped / everything dropped).
- Finding 2 (major): **fixed**. `only_folders_below_the_start_folder_come_back` covers `/etc`, the parent `/home/user` and the start folder itself; only `ROOT/src` comes back and is saved. The notes record the mutant with only the `give_back` line removed (l.1309, the identical local-restore line l.468 kept) as red: `left: ["/etc", "/home/user", ".../src"]`.
- Finding 3 (minor): accepted as D-SSH2-46, no change.

### New state judged
- **Held ids are never connectable.** A held id has no registry row, so `connect` and `follow_ssh` cannot place it; it only rides through `SshMemory` into the next save. SEC-S2-23 still holds: no new call path, and the spy test is unchanged.
- **`StoreSeen` is set only by a store read.** It is written only in `load_saved_connections`. `Unread` is fail-safe: it keeps the user's lines and drops nothing.
- **Known limit, S2-19's job.** If the store changes during the run (a failed entry fixed or removed through the UI), `StoreSeen` keeps the restore-time view until the next start: a removed held id is saved once more, then dropped at the next start. A fixed entry works now (it joins the registry; `listed` avoids a duplicate, and its folders come back on connect from `mem.folders`). No loss and no secret either way. S2-19 should re-run `load_saved_connections` when the store changes, as the notes' Left list says.
- Nothing new opened: no entry field, host or secret reaches `SshMemory` or the file (SEC-S2-2), and the path checks are unchanged.

### Files read (round 1)
- session.rs and session_tests.rs diff bd650bdd..3699e28f; session.rs l.1335-1366 (`ssh_snapshot`, full)
- $TEAM_WS/04_dev_S2-18a.md from "## Fix round 1"

### Rule check S2-18a (round 1)
| Rule | Result | Evidence |
|---|---|---|
| AC-12 | pass | The finding-1 edge is fixed: a failed entry and a refused store each keep `[ssh_conn]` and get their folders back once the store is fixed (2 new tests). The main path is unchanged (round-0 tests). |
| SEC-S2-2 | pass | Held state is ids plus server paths only (`StoreSeen` holds `ConnId`s); `the_session_keeps_connection_ids_and_server_folders_only` is unchanged. |
| SEC-S2-23 | pass | Held ids have no registry row and cannot connect; no new backend or SecretStore path; spy test unchanged. |
| USER-13 | pass | Code decides keep or drop from the store read (`StoreSeen`), with no user or model step. |
| REAL | pass | No change to what is shown. |
| USER-21 | pass | New tests use host.example, 192.0.2.10, /home/user, project-a, /etc. |
| BASE-3 | pass | Red on the old session.rs (12 passed / 2 failed, right reason), green 14/0; mutation of the `give_back` filter is red; related 74/0, clippy rc=0 (notes). |

APPROVED
