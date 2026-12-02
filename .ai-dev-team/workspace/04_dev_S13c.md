# S13c S13b review follow-ups (m1, m2) + first compile of the merged batch

Worktree: .claude/worktrees/s13c (branch team/s13c from 105817e). Mode: fix. Side: be. Batch build (USER-20).

## Progress
- step 0: notes created; check 1 (untouched tree) queued
- check 1: exit 0, 0 errors, 0 warnings: no merge fallout to fix
- [read] S13b/DC6 notes, workspace.rs, app_workspace.rs, slash.rs, place_audit_tests.rs, every `paths()` / `named_paths()` / `non_utf8_root()` caller
- [code] m1: LocalPath made at `/ws save` (active place) and `open_workspace_read` (active place); `from_file` / `from_folder_or_file` / `save_workspace` take `&LocalPath`
- [code] m2: typed accessors `local_paths` / `local_named_paths` / `on(place)`; `paths()` test-only; every production caller moved; remote `workspace_of` replaced by `distinct_folders`
- [audit] MARKED rows updated (counted per file, HEAD vs tree, script qa-artifacts/S13c/markers.py)
- [fmt] rustfmt --edition 2024 on the 18 changed files
- check 2: exit 101, 1 error: `commands/search.rs:818` `.map(crate::workspace::Workspace::paths)` (a path-form caller my `.paths()` grep missed)
- [code] fixed: `.map(|ws| ws.on(place))` with `// place: own-place`, search.rs own-place row 2 → 3; rustfmt on the 2 files
- check 3 (USER-20: "if it fails, fix and run it once more"): BLOCKED-STEP, the run was denied by the permission classifier; not retried another way (BASE-34)

unverified: tree not compiled since the check-2 fix (one line in commands/search.rs + one MARKED row). Every other change compiled in check 2 up to that error: rustc stopped at the first crate error, so later type errors in vr-ide (lib) or its tests cannot be ruled out. The gate's compile is the proof.

## Merge fallout (step 0)
None. Check 1 on the untouched 105817e (S13b × DC6 × DC7 × S14):
```
    Checking vr-server v0.1.0 (.../worktrees/s13c/crates/vr-server)
    Checking vr-ide v0.1.0 (.../worktrees/s13c/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 40.27s
exit 0          (0 errors, 0 warnings; qa-artifacts/S13c/check1.log)
```
DC6 code does not read `Root.path` (DC6 uses `cleanup::local_roots`, which went through `Workspace::paths()`; now `local_paths()`).

## m1 — the LocalPath is made where the place is known
- `commands/slash.rs` `ws_save` (now `pub(crate)` for the test): right after the path is resolved, `At::new(app.active_place(), &path).local()` → `Err("<path>: <DocError::NotLocal>")` before any I/O; `app.save_workspace(&local, …)`.
- `app_workspace.rs` `save_workspace(&mut self, local: &LocalPath, seen)`: no LocalPath of its own any more (the always-`Some` `At::new(LOCAL, path)` is gone); its 6 marked lines are `local` (a `LocalPath`) instead of `guarded`.
- `app_workspace.rs` `open_workspace_from` = command guard + new `pub(crate) open_workspace_read(file, roots)`: the file becomes `At::new(self.active_place(), f).local()` (None → `WorkspaceError::File("<path>: NotLocal")`), and a non-empty folder list on a non-LOCAL active place is refused the same way, both before the job starts. The job calls `Workspace::from_file(&LocalPath)`.
- `workspace.rs` `Workspace::from_file(file: &LocalPath)`: version via `DiskVersion::of_local(file)`, read via `vr_config::read_workspace(file.as_path())` — the read is gated by the type now, not only the version. Marker `guarded` → `local`.
- `workspace.rs` `Workspace::from_folder_or_file(file: &LocalPath)` (it calls `from_file`): its 2 marked lines `guarded` → `local`. Its caller `open_folder_or_workspace` makes the LocalPath with `PlaceId::LOCAL` on purpose: `/ws open`'s path is always the window's own workspace's (`slash::arg_place` → LOCAL, USER-13) and the Open picker lists LOCAL's folders; `/ws open` is `Placed` and opens a local folder while an SSH place is active by design, so the active place would change behaviour there.
- `cli.rs` (LOCAL_STATE): `At::new(PlaceId::LOCAL, &target).local()` — command-line paths are this machine's.

## m2 — typed folder lists (chosen over audit patterns)
Choice: typed accessors. Why smaller and safer: adding `.paths()` / `.named_paths()` / `.non_utf8_root()` to PATTERNS would need ~20 production markers plus a change of the `own-place` rule (it is reserved for `.on(` lines and enforced by `place_audit_at_on_lines_and_own_place_marks_match`), and the compiler would not see a new caller. The typed split reuses S13b's `Root::local_path` / `Root::on` contract, so every new bare-path exit of an SSH place is an `.on(` call the existing audit already counts, and every old caller had to be revisited by the compiler.
- `Workspace::paths()` → `#[cfg(test)]` only (≈100 unit-test assertions keep it; tests are not audited). `tests/remote_guard.rs` (integration, cannot see cfg(test)) moved to `s.ws.on(id)` ×2 and `place.ws.on(place.id())`.
- New `Workspace::local_paths() -> Vec<PathBuf>`: `Root::local_path` of each root; empty for a server workspace.
- New `Workspace::on(place) -> Vec<PathBuf>`: the folders only when the workspace is `place`'s; named `on` so each vr-ide call matches the `.on(` pattern and needs `own-place`.
- `named_paths()` → `local_named_paths()` (LOCAL only; callers: `Workspace::add`, `App::add_root_checked`). The explorer's SSH sections use a new `explorer::named_roots(ws, place)` built on `Root::on` (marked).
- `non_utf8_root()` keeps its name, now `Root::local_path` of each root (callers: `save_workspace`, `remember_workspace`, both LOCAL).
- `recent_entry()` / `to_toml()` use `local_paths()`: a server folder can never reach the local recent list or a local workspace file (AC-R20 by type).
- Callers: LOCAL → `local_paths()`: app.rs:751, app_workspace.rs (finish_open, roots_changed), git.rs `roots_changed`, session.rs `restore_explorer` / `snapshot`, cleanup/mod.rs `local_roots`, search.rs `in_workspace_at` LOCAL branch. Own place → `on(place)` + `// place: own-place`: app_workspace.rs `finish_server_add` ×2, commands/search.rs `in_workspace_at` server branch and `scope_roots`, places.rs `add_ssh` / refill ×2, remote/lifecycle.rs `release_place_roots`, git.rs `sync_places`, remote/mod.rs `reconnect`; session.rs `ssh_sections` (LOCAL_STATE, no marker).
- remote/mod.rs `workspace_of(paths) -> Option<Workspace>` built server paths into a LOCAL-tagged `Workspace` (via `Workspace::single`) only to dedup them; with `local_paths()` that would have returned server paths as local ones. Replaced by `distinct_folders(paths) -> Option<Vec<PathBuf>>`: the same lexical rule as `add_checked` (repeat / inside / holding an earlier one left out), no `Workspace`.

## MARKED changes (place_audit_tests.rs), counted per file (HEAD → tree, qa-artifacts/S13c/markers.py, then +1 search fix)
| File | Marker | Before | After |
|---|---|---|---|
| app_workspace.rs | guarded | 6 | row removed |
| app_workspace.rs | local | – | 6 |
| app_workspace.rs | own-place | – | 2 |
| commands/explorer.rs | own-place | 3 | 4 |
| commands/search.rs | own-place | 1 | 3 |
| git.rs | own-place | 5 | 6 |
| places.rs | own-place | – | 2 |
| remote/lifecycle.rs | own-place | – | 1 |
| remote/mod.rs | own-place | – | 1 |
| workspace.rs | guarded | 8 | 5 |
| workspace.rs | local | – | 3 |
The script's HEAD counts matched the MARKED rows of every touched file (app.rs differs by one `local` comment that is not on an audited line; app.rs markers unchanged). Each new marker is the comment line right above its single `.on(` / audited line after rustfmt; no own-place line holds another audited pattern. Slash.rs markers unchanged (the `/ws save` canonicalize line stays `guarded`, now after the NotLocal check).

## Check results
- check 1 (untouched tree): exit 0, 0 errors, 0 warnings — `qa-artifacts/S13c/check1.log`
- check 2 (after m1/m2): exit 101
```
error[E0599]: no associated function or constant named `paths` found for struct `Workspace` in the current scope
   --> crates/vr-ide/src/commands/search.rs:818:47
818 |             .map(crate::workspace::Workspace::paths)
error: could not compile `vr-ide` (lib) due to 1 previous error
```
- fix: search.rs `scope_roots` → `.map(|ws| ws.on(place))` (own-place); MARKED search own-place 3.
- check 3: not run — denied by the permission classifier (BLOCKED-STEP). `git grep -n "Workspace::paths\|::named_paths\|named_paths)"` over src and tests now finds nothing.

## Tests for the gate
- `place_tests::place_workspace_file_past_the_guard_is_not_local_on_an_ssh_place` (new, m1): SSH place active; `slash::ws_save` (past the guard) returns the NotLocal text, the target file is not created, the workspace file is unchanged; `open_workspace_read(Some(real .vr-workspace file), [])` and `open_workspace_read(None, [real local folder])` return `WorkspaceError::File(..NotLocal..)` and the workspace roots and file stay as before.
- `workspace_tests::roots_carry_the_place_of_their_workspace` (extended, m2): LOCAL workspace: `local_paths() == on(LOCAL) == roots`, `on(PlaceId(2))` empty, `local_named_paths` paths == roots; server workspace: `local_paths`, `local_named_paths`, `on(LOCAL)`, `recent_entry().roots` empty, `on(PlaceId(2))` == its folder.
- `workspace_tests::non_utf8_root_names_only_a_folder_of_this_disk` (new, m2): a non-UTF-8 server folder gives `None`, the same path in a LOCAL workspace gives it.
- `remote::distinct_folders_tests::distinct_folders_keeps_the_first_of_overlapping_server_folders` (new): repeat / inside / holding dropped, `/home/bob/projects` kept next to `/home/bob/proj`, empty → None.
- Changed call shapes, same meaning: `workspace_tests::save_workspace_round_trips_and_never_overwrites_an_unseen_version`, `workspace_ui_tests` (linked-folder save, non-UTF-8 save), `workspace::tests::from_paths_keeps_missing_roots_and_reports_refused_ones` (`test_local(..)`); `tests/remote_guard.rs` SSH section / session-restore asserts (`ws.on(id)`).
- `place_audit_*` suite: the MARKED rows above; `place_far_caller_guards_hold_in_a_remote_window` (open_workspace_from still `Ok(())` + refusal notice).
- Existing behaviour suites for the moved callers: remote_connect_ws_tests, remote_connect_wiring_tests, remote_lifecycle_tests, session_tests, search_tests / remote_search_tests, git_tests / remote_git_tests, cli tests (workspace-file launch).

## Deviations
- m1 also gates the folder list of `open_workspace_read` on a non-LOCAL active place (not only the file), so "touch no disk" holds for both recent-entry shapes.
- `open_folder_or_workspace` keeps `PlaceId::LOCAL` (reason above); using the active place would refuse a by-design `/ws open` of a local folder while an SSH place is active.
- remote/mod.rs `workspace_of` replaced (not in the review text): needed so `local_paths()` can never return server paths.
- `ws_save` made `pub(crate)` for the test (the guard runs in the slash dispatcher, so calling it is "past the guard").
- Check count: the brief's two checks were used; the USER-20 rerun after the failing second check was denied, so the last fix is uncompiled.

## Out of scope noticed
- `open_folder_or_workspace` comment "LOCAL's folders only: an SSH place's Open goes through its own server picker" is accurate for the picker but `/ws open <path>` typed while an SSH place is active opens a local folder (Placed + `arg_place` LOCAL) — by design per USER-13, noted only.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| local-only folder list | `Root::local_path` (S13b) | `Workspace::local_paths` maps it; same contract |
| own-place folder list | `Root::on` / `At::on` + audit `.on(` pattern | `Workspace::on(place)` named so the audit counts its calls; no audit rule change |
| test LocalPath | `workspace::test_local` (S13b) | reused in workspace / workspace_ui tests |
| SSH-active app for a test | `place_tests::remote_app` | reused |
| server-path dedup | `Workspace::add_checked` / `check_against` | same rule inlined in `distinct_folders` (a `Workspace` would be LOCAL-tagged) |
| capability index | capabilities.md | S13c line appended |

## Self-review
- Behaviour: every LOCAL caller sees the same list (App.workspace is LOCAL); every SSH caller passes its own place id, so `on` returns the same list as `paths()` did. `distinct_folders` keeps exactly the paths `add_checked` kept (equal ⊂ starts_with). `/ws save` on LOCAL: same LocalPath as before; `open_workspace_from` with LOCAL active: same flow.
- Error text: NotLocal uses `DocError::NotLocal`'s Display like the old `save_workspace` line (English, as before).
- Audit: markers re-checked after rustfmt (explorer chain comment sits right above the `.filter_map` line; search `scope_roots` comment right above `.map`).

## Place rules (brief)
- "A path typed for a server never reaches local I/O through the typed API": pass — `/ws save`, `open_workspace_read`, `from_file`, `from_folder_or_file`, `save_workspace` take or make a LocalPath for the path's place; `local_paths()` / `on(place)` replace the any-place `paths()`; test `place_workspace_file_past_the_guard_is_not_local_on_an_ssh_place`.
- "place_audit markers and MARKED counts stay exact": pass (pending the gate) — MARKED table above, counted per file (markers.py HEAD vs tree, plus the search fix); the gate's `place_audit_*` tests are the proof.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no stage/commit/stash/checkout/restore/reset; `git status --short` shows only unstaged edits in the worktree |
| BASE-24 | pass | nothing staged; no merge resolved in this task |
| BASE-16 | pass | `## Reuse`: Root::local_path / Root::on / test_local / remote_app reused; capabilities.md line added |
| BASE-34 | pass | check 3 denied → recorded BLOCKED-STEP, not retried by another command or wrapper |
| BASE-51 | n-a | no mutation or experiment on a project file |
| COST-8 | pass | code edits via Edit and `perl -pi -e`; notes via Write/Edit; capabilities line via one `printf >>` (no heredoc) |
| USER-20 "each task may run ONE queued compile check" | pass | check 1 (exit 0) and check 2 (exit 101) through run-heavy.sh, both queued; fix + rerun attempted once, denied; no cargo test/clippy/build |
