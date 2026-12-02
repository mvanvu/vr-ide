# Review S5 — terminals per place (TermTab place + role, spawn cwd per place, reload LOCAL only)

Scope: worktree `.claude/worktrees/s5` (team/s5 at 4b59144, uncommitted), `git diff` of 6 files (no untracked source files; target-s5/ ignored). Notes `04_dev_S5.md`. Tools: Read, Bash (read-only git/grep/sed), Write (this file only).

Verdict: **APPROVED** (no blocker/major/critical/high; 2 minor findings, 1 accepted proof gap).

## Findings

[minor] crates/vr-ide/src/commands/terminal.rs:1361 — `At::on` used outside a place's file system, against its own doc contract
Scenario: `vr-core/src/place.rs:115` says "Only a place's own file system calls it". `spawn_remote` now calls `d.on(place)` to get the server path to send. The behaviour is correct: a path of another place gives `None`, so the server's home is used. But the documented invariant is now false. S13a's sweep (when `.on(` joins PATTERNS) will flag it, and a later caller may copy the pattern with the wrong id.
Fix: update the `At::on` doc to name the spawn path as the second allowed caller, or add a `// place:` marker that the audit counts. The notes already list this for S13a; the leader should make sure the row carries it.

[minor] crates/vr-ide/src/places.rs:179-181 / commands/terminal.rs:116 — the `UNNAMED_SERVER` sentinel is safe by count, not by a guard
Scenario: `UNNAMED_SERVER = PlaceId(u32::MAX)`. `reserve_id` does `self.next += 1` with no bound, so the sentinel could only become a real id after about 4.29e9 reservations. That cannot happen in practice. Aliasing today: `set_remote` is called only on AI session tabs (`ai/remote.rs:378,405`), never on `app.terminal.tabs`, so `restart`, `spawn_remote` and `server_tab_dir` never get the sentinel. `tab_place` maps it to `places.window`. When there is no window place, `active_place` drops it through `places.has()` → `last`. `is_remote()` is true, so `foreground_name`, `foreground_pgid`, `foreground_command` and `kept_terminals` all treat it as a server tab, which fails closed. No path sends a spawn to a place through it.
Fix (optional, until S8a removes the sentinel): `debug_assert!(self.next < u32::MAX)` or `checked_add` in `reserve_id`, so the invariant in the comment is enforced.

Accepted (no test asked): reload.rs:265. Mutating the place check in `foreground_command` alone stays green, because `foreground_pgid()` already returns `None` for every non-LOCAL tab (`terminal.rs:231`). The check is defence in depth, and `reload_records_only_commands_of_local_tabs` pins the behaviour. Accepted.

## Checked, no finding
- SEC-S6, every spawn path:
  - New tab: `new_tab_place` = `start_place(active_place())`. LOCAL → `local_tab_dir`, which is a `LocalPath` built only from `Root::local()` or home. `spawn(&LocalPath)` enforces this by type.
  - SSH: `server_tab_dir(place)` reads only `places.ssh(place).ws`. It uses the active document's root only when `View.place == place`. The old-window fallback runs only when `place == window_place()`, which is LOCAL in a local window and so never matches a foreign place.
  - `spawn_remote` gets its connection from `places.ssh(place).live()`. A place that is not live gets a "not connected" notice that names the validated target only, and nothing is sent.
  - Restart: the server cwd is reused only when `tab.place() == place`; otherwise the dir is recomputed for that place. Local restart uses `active_root().local()` or home, which is the same result as the old `work_dir()` in a local window.
  - `add_tab_in` (session restore) wraps its path in `At(window_place)` or `LocalPath` exactly as before.
  - The ai/* callers go through `set_remote` → sentinel and do not use this spawn path.
- B5 on master: on master only the window place exists. `start_place` maps LOCAL to the window's place, so a remote window still starts every new or restarted shell on its server. `server_tab_dir`'s window branch → `active_root()` (whose `active_root_by` already falls back to the first non-missing root, then primary) = the old `remote_tab_dir`. `new_tab_dir` is unchanged in both branches. `become_local` refuses while terminals exist (`place.rs:296`), so no server tab is left over. `spawn_sized`'s refusal, `place_allows` and the fence are untouched. The connection is the same `Remote` (an Arc handle cloned in `map_window_place`).
- Reload: `s.terminal.folders` is built 1:1 from `kept_terminals`, which already excludes `is_remote`, `ssh` and connect tabs. The swap to `folders.is_empty()` is equivalent for a local window and records nothing for a remote snapshot. The test also covers a LOCAL leftover tab in a remote window.
- places.rs `tab_place` edit outside the row: needed so the Terminal row of `active_place` reads the tab's own place (red proof batch C). There are 7 lines and no other change.
- Tests vs master: the only `-` line in S5's own test diff is its own MARKED count (terminal.rs guarded 4→2, local 2, both matching the markers at :222, :640, :644, :1314). The `git diff master -- '*tests*'` deltas come from S4 on master (snapshot `render_tabs_long_place_tag`, remote_file_tests), not from S5. No assert was removed.
- `git diff | grep -nE '\|\| true|&& false'` → empty (exit 1). All mutations are restored.
- F1: terminal_full_tests are in the dev's related run (695 passed); no full-screen code was touched.
- USER-13: code picks the place and folder of every start; nothing is asked of the user or the model.
- Merge with master (S4) touches none of the S5 files.

## Files read
- crates/vr-ide/src/commands/terminal.rs: read
- crates/vr-ide/src/places.rs: read
- crates/vr-ide/src/reload.rs: read
- crates/vr-ide/src/reload_tests.rs: read
- crates/vr-ide/src/remote_terminal_tests.rs: read
- crates/vr-ide/src/place_audit_tests.rs: read
- Followed contracts: vr-core place.rs (`At::on/local`), workspace.rs (`Root::local`, `active_root_by`), app.rs (`active_root`, `work_dir`), place.rs (`become_local`), places.rs (`reserve_id`, `map_window_place`, `active_place`), session.rs (`kept_terminals`, snapshot folders), ai/remote.rs (`set_remote` callers).

## Rule check S5
| Rule | Result | Evidence |
|---|---|---|
| SEC-S6 | pass | `spawn(&LocalPath)` terminal.rs:1199; `local_tab_dir` :636; `server_tab_dir` :688 (place-only roots, `on_place` filter); `spawn_remote` :1361 sends only `dir.on(place)`; restart :1145 reuses cwd only for the same place; test `remote_terminal_spawn_cwd_per_place` + red batch B |
| AC-S1 | pass | `remote_terminal_new_terminal_in_ssh_place_starts_on_server` checks place, cwd and the server shell's `$PWD`, plus restart per place; red batch A/C |
| B5 | pass | old-window behaviour is the same by trace above; place_allows/fence/spawn_sized untouched; remote_guard 11/11 and remote_terminal_* green (notes) |
| Reload records only LOCAL | pass | reload.rs:199 and :265; tests `reload_records_only_commands_of_local_tabs`, `reload_of_a_remote_window_records_no_terminal_command` |
| places.rs edit / UNNAMED_SERVER | pass | sentinel never reaches a spawn path; cannot alias a real id in practice (minor hardening above) |
| F1 full screen | pass | no full-screen code touched; terminal_full_tests green in the related run |
| BASE-51 | pass | red proofs A/B/C logged; the one green mutation (foreground_command place check) is accepted as defence in depth |
| No test weakened vs master | pass | only S5's own MARKED count changed; the other deltas are S4's |
| Mutation grep empty | pass | exit 1, no output |
| USER-13 | pass | the start place and folder are decided in code |
| Process (COST-8/COST-16) | n-o | dev self-reported one heredoc append and one cargo check outside run-heavy; no effect on the code |
