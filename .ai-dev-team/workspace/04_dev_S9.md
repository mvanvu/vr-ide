# S9 Local-only commands, typed paths and completion per place, /ssh base, welcome
Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/s9 (branch team/s9 at 93f3d7f), target dir target-s9 (kept: 39 GB free, D125). Nothing staged or committed.

## Progress
- [1] notes created; plan 02_plan-ssh-ws.md, spec Track S, S2/S7 notes, user-rules read
- [2] note: S7 is NOT on master 93f3d7f (log has S1, S2, S3, S4, S4b, S5, S6); nothing of S9 depends on it
- [3] code: slash.rs, completion.rs, ssh.rs (B3), workspace.rs (SEC-S2), team.rs, place_table.rs (RemoteOk → Placed, + place.rs one line), explorer.rs (refuse_other_place pub(crate))
- [4] tests written: ssh_tests 1, slash_tests 6, team.rs tests 1, welcome_tests 1
- [5] run1 (build 3m32s): 6 ok, 3 test-side fixes (last root cannot be removed; an empty candidate list shows the command row `/save-as [path]`)
- [6] red proofs m1, m2, m3 (below); all restored by cp, cmp → restored-identical
- [7] run5: rustfmt, related 807 passed / 1 failed (i18n key, merge route), remote_guard 11 ok, guard exit 0; capabilities.md S9 line

## Files changed (worktree team/s9)
- crates/vr-ide/src/commands/slash.rs
  - `DirListing.place`: a completion listing is keyed by (place, folder) (`is_of`). `DirListing::read_on(app, place, base)` lists an SSH place's folder through `places.fs(place).children(..)` (bounded by READ_LIMIT). The listing is empty when the place has no connection.
  - `read_listing(app, place, base)`: the old remote window → empty (AC-R17, B5); SSH place → `read_on`; LOCAL → this disk (never the accounts folder). `cached_listing(app, place, dir)`.
  - `arg_place(app, name)`: code picks the place a path argument names (USER-13). `/save-as` → `file::typed_place`; `/run` → `terminal::new_tab_place`; every other path (`/ws …`) → `window_place()` (LOCAL in a local window).
  - `home_of(app, place)`: `$HOME` for LOCAL; a live SSH place's `remote.info().home`.
  - `place_base(app, place)`: the active file picks the root only when that file is on `place`. Otherwise it is the place's first root, else its home. In the window place with its own file, the result is unchanged (`work_dir()`, or the old window's active root).
  - `active_file_place`, `place_name` (`SSH: <target>`, SEC-S8).
  - `resolve_arg_at(app, place, arg)`: on an SSH place `~` is the server home and `~user` is refused; LOCAL delegates to `resolve_arg`.
  - `resolve_arg`: a relative path now uses `place_base(LOCAL)`, so a server file never picks a local root. Absolute paths and the old window are unchanged.
  - `ws_path` → `resolve_arg_at(window_place)`, which is the same as before (server_arg folded in).
  - `split_path_arg`, `prepare`, `path_candidates` work per place.
  - `save_as`: target by `resolve_arg_at(typed place)`; `is_dir` only on LOCAL (SEC-R8).
  - `ws_remove` with no name: refused with `slash.ws_remove_other_place` when the active file is on another place (SEC-S2).
- crates/vr-ide/src/commands/completion.rs: `path_cands(app, place, base, …)`, `resolve_from(base, p, home)` (`~` = place home), `/run` and Path args use `arg_place` + `place_base`, `/ssh` file args LOCAL; `/ai <tool> @` lists no local account while an SSH place is active (`|| !app.active_place().is_local()`); local `home()` removed.
- crates/vr-ide/src/commands/ssh.rs: `active_base` uses the active file only when its `View.place` is LOCAL (B3, SEC-S6).
- crates/vr-ide/src/commands/workspace.rs: `remove_folder` refuses a root row of another place's section with `explorer::refuse_other_place` (SEC-S2; the S3 carried note).
- crates/vr-ide/src/commands/team.rs: `import_board` refuses with the table's notice while the active place is SSH (`allowed_at(rule, active_place())`); test added.
- crates/vr-ide/src/place_table.rs: `RemoteOk` → `Placed` with new docs; PLAIN_SSH doc says S10a turns it to `Any`.
- Deviations (outside the row): crates/vr-ide/src/place.rs one line (`Where::Placed` in `allowed_at`, forced by the rename); crates/vr-ide/src/commands/explorer.rs `refuse_other_place` made `pub(crate)` (reuse, BASE-16).
- Tests: ssh_tests.rs, slash_tests.rs, ui/tests/welcome_tests.rs, commands/team.rs (tests module).
- .ai-dev-team/capabilities.md: S9 line.

## Tests added
- `ssh_tests::ssh_base_ignores_server_doc` (B3, SEC-S6): the plan's named test. A LOCAL file in root `second` → `second`. The same path as an SSH place's file → `first`.
- `slash_tests::save_as_of_a_server_file_never_stats_this_disk` (SEC-R8, SEC-S1): `/save-as sub`, where `sub` is a local folder → no "sub is a folder" error, and nothing is written into the local `sub`.
- `slash_tests::save_as_completion_of_a_server_file_lists_no_local_folder` (SEC-S1): a LOCAL file offers `sub/`; a disconnected SSH place's file offers nothing, and Tab changes nothing.
- `slash_tests::save_as_completion_lists_the_server_folder_of_a_live_place` (AC-S2, SEC-S1, SEC-S2), on a live testkit server:
  - The server file offers `server-only.txt` and `src/`, never `local-only.txt`.
  - The LOCAL listing that `/ws add` cached for the same folder is not served for the server folder.
  - `~/x` resolves to the server home; `~alice/x` is refused.
- `slash_tests::ws_remove_without_a_name_never_follows_a_server_file` (SEC-S2): with a server file active, `/ws remove` gives the error and both roots are kept.
- `slash_tests::remove_folder_on_a_section_root_keeps_the_local_root_of_the_same_path` (SEC-S2): a section root row → one `explorer.other_place` notice and the roots are kept; the window's own root row → that root is removed.
- `slash_tests::ai_account_completion_is_local_only` (D36 Q4): SSH active → `@w` is not completed; LOCAL active → `@work`.
- `commands::team::tests::team_import_board_is_refused_while_an_ssh_place_is_active` (SEC-S3): no board, and the notice is `not_available("The team board")`; LOCAL again → imported.
- `welcome_tests::welcome_keeps_both_entries_and_a_local_disk_with_an_ssh_place_active` (plan §3 welcome row): a characterisation lock, green before and after (no welcome code change, see Decisions). Add workspace and SSH entries and hits at 120x40, 80x24 and 40x12; disk path = home.

## Commands run (CARGO_TARGET_DIR=target-s9; heavy runs through run-heavy.sh; scripts and logs in qa-artifacts/S9/)
- run1.sh: `cargo test -p vr-ide --lib --no-run` → `Finished test profile … in 3m 32s`. S9 tests → `6 passed; 3 failed`: test-side fixes as in [5].
- Red proofs (BASE-51). Copies: `qa-artifacts/S9/{ssh,workspace,team,completion,slash}.rs.m1.pre-mutation` and `slash.rs.m3.pre-mutation`. Each was restored by `cp`, and `cmp` printed `restored-identical` for every file.
  - m1 (run2_m1.log, `6 failed`):
    - ssh.rs: any file picks the base → `ssh_base_ignores_server_doc` FAILED (:1951).
    - workspace.rs: no place check → `remove_folder_on_a_section_root…` FAILED (:1458).
    - team.rs: checked against LOCAL → `team_import_board_is_refused_while…` FAILED (team.rs:382).
    - completion.rs: no active-place check → `ai_account_completion_is_local_only` FAILED (:1486).
    - slash.rs: ws_remove refusal off → `ws_remove_without_a_name…` FAILED (:1437); an SSH listing read on this disk → `save_as_completion_lists_the_server_folder…` FAILED (:1414).
  - m2, slash.rs, the pre-S9 routing (`/save-as` on the window place, the active file always picks the base) (run3_m2.log, `3 failed`):
    - `save_as_of_a_server_file_never_stats_this_disk`: left `Some("sub is a folder")`.
    - `save_as_completion_of_a_server_file_lists_no_local_folder`: left `["sub/"]`.
    - `save_as_completion_lists_the_server_folder_of_a_live_place`: left `["src/"]`.
  - m3, slash.rs: `DirListing::is_of` ignores the place (run4_m3.log, `1 failed`) → `save_as_completion_lists_the_server_folder_of_a_live_place`, left `["src/"]` (the LOCAL cache served).
- run5.sh, on the restored final code:
  - `rustfmt --edition 2024` on the 11 changed .rs files → exit 0.
  - Related: `cargo test -p vr-ide --lib -- slash_tests:: ssh_tests:: completion_tests:: welcome_tests commands::team:: place explorer workspace remote_ config_reload i18n` → `807 passed; 1 failed; 3 ignored`. The 1 is `i18n_tests::every_key_a_call_site_names_has_an_english_entry`: "commands/slash.rs: slash.ws_remove_other_place" (the merge route, keys below).
  - `cargo test -p vr-ide --test remote_guard` → `ok. 11 passed; 0 failed … 127.49s` (file unchanged).
  - Guard as written: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile … in 1m 03s`, exit 0.
- `git diff | grep -nE '\|\| true|&& false'` → empty (grep exit 1).

## i18n keys (leader merges into en.toml / vi.toml)
- `slash.ws_remove_other_place`
  - en: "/ws remove: the active file is on {place}; name the folder to remove"
  - vi: "/ws remove: tệp đang mở thuộc {place}; hãy ghi tên thư mục cần gỡ"
  - Until it is merged, `i18n_tests::every_key_a_call_site_names_has_an_english_entry` fails on this key only. The tests compare against `app.tf(..)`, so they pass before and after the merge.

## Decisions (user away; code decides, recorded here)
1. PLAIN_SSH stays `LocalOnly` (B5): `place_tests::place_table_phase_one_local_only_rows` asserts `ssh.connect` and `/ssh`, and must stay unchanged until S10a. The row doc tells S10a to make it `Any`.
2. `config_reload.rs`: no code change. Its `is_remote()` branch is the old window's guard. LOCAL-only reload needs the place of the event or document, which only the app.rs callers have (S10a owns app.rs: :1034 rewatch, :1091 close_doc, :2074 watch events). S10a should call `config_file_changed` / `is_config_file` only for LOCAL events and views. commands/file.rs `after_local_write` is already LOCAL-only (S4).
3. `commands/app.rs` quit: no change. "Quit asks once, counting every place" belongs to the lifecycle (S10b).
4. welcome.rs and welcome_accounts.rs: no code change.
   - A local window with SSH places already shows both entries and the local accounts. The disk figure comes from `App.workspace` (LOCAL).
   - Only the old window hides them (B5), until S10a.
   - A lock test was added.
5. workspace.rs Add Folder and Open with an SSH place active: unchanged (`/ws add` = LOCAL; `server_picker` stays on the old window).
   - A picked server folder would land in `App.workspace` until S10a's app_workspace.rs routes picks per place, so the server picker for non-window places belongs to S10a.
6. Server path completion runs `PlaceFs::children` on the UI thread, as the explorer's listing does. RemoteFs answers from its cache after LIST_WAIT. The old remote window still completes nothing (B5).

## Notes for later rows
- S10a: PLAIN_SSH → `Any`; `place_allows` → `allowed_at(active_place())`, after which team.rs's inner check is a second guard; config reload LOCAL-only at the app.rs callers; the server folder picker per place (workspace.rs `server_picker` takes the place).
- S13a audit: no new audited pattern lines; marker counts unchanged (slash.rs save_as line keeps `guarded`).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| typed-path place, doc place | commands/file.rs (S4) | reused `typed_place`, `doc_place` |
| terminal start place | commands/terminal.rs (S5) | reused `new_tab_place` |
| place workspace | place_jobs.rs (S4) | reused `workspace_of` |
| other-place refusal | commands/explorer.rs (S3) | reused `refuse_other_place` (made pub(crate)), `section_title` |
| local-only rule check | place.rs (S2) | reused `allowed_at`, `not_available` |
| live SSH place fixture | explorer_tests `two_places` (private) | same pattern in `slash_tests::placed` (its own second root) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-13 "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | pass | which place a typed path, a completion, `/ssh` base, Remove Folder and team import act on is decided by code (`arg_place`, `place_base`, `active_base`, row place, `active_place()`); nothing asks the user or a model |
| SEC-S2 (cross-place keys) | pass | remove_folder checks `row.place == app.explorer.place` (carried note); `/ws remove` default never follows a server file; completion cache keyed by place (m1/m3 red) |
| SEC-S1 (place confusion) | pass | server paths never stat/list this disk (`save_as`, `read_listing`); m2 red |
| SEC-S3 (local-only) | pass | team import refused with SSH active; `/ai @` accounts not offered |
| SEC-S6 / B3 (`/ssh` base) | pass | `ssh_base_ignores_server_doc` green, red under m1 |
| B5 (behaviour-neutral on master) | pass | `place_allows` untouched; PLAIN_SSH kept; old window completes nothing, `ws_path`/`server_arg` semantics kept; `remote_guard` 11/11 and place_tests unchanged and green |
| AC (row: `ssh_base_ignores_server_doc`) | pass | green; red proof m1 |
| AC-S2 | pass | `save_as_completion_lists_the_server_folder_of_a_live_place` |
| BASE-1 | pass | row files + two one-line deviations (place.rs, explorer.rs) named above |
| BASE-3 / BASE-51 | pass | tests first-run red where behaviour changed; m1–m3 from copies, cp back, cmp restored-identical |
| BASE-4 | pass | trimmed real output above |
| BASE-5 / COST-1 | pass | builds/tests via run-heavy.sh |
| BASE-10 / COST-10 | pass | related sets incl. remote_*, place*, explorer, workspace, completion, welcome, team, i18n |
| BASE-14 / COST-3 | pass | background runs, no polling |
| BASE-15 / COST-9 | pass | nothing killed; nothing left running |
| BASE-16 | pass | Reuse table; capabilities.md line |
| BASE-17, BASE-18 | pass | nothing installed; no agents |
| BASE-19 | pass | notes before the first change; progress lines |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard exit 0 |
| BASE-35 | pass | English code/comments, no AI attribution |
| BASE-38 | pass | rustfmt only on the changed files |
| BASE-46 | pass | final runs on restored code |
| COST-8 | pass | code edits with Edit/Write only; rustfmt as formatter |
| COST-22 / BASE-54 | pass | output only in target-s9 (kept, disk 39 GB free) |
| D125 | pass | no account/ssh/state store read |
| i18n route (§6) | pass | key listed above, en.toml/vi.toml not edited |

n-a: BASE-6, BASE-8 (no dependency change) · BASE-7 (no commit) · BASE-12, BASE-13 (no other repo/shared env) · BASE-20 (nothing removed) · BASE-21 (no secrets) · BASE-32 (no product decision left open: decisions recorded above) · UI design rules (no UI change; welcome unchanged).

## Fix round 1 (review_S9.md findings 1-4; a fresh agent after the COST-16 hand-over, head 5083eea)
### Progress
- [F1] section created; review_S9.md, D133 and this file read
- [F2] 5 tests added to slash_tests.rs (rename, /run x2, copy-relpath, D133); `terminal::line_place` added first as a stub with the old decision (`new_tab_place`)
- [F3] red run on the pre-fix code (qa-artifacts/S9/fix1_red.log): `1 passed; 4 failed` — rename (error None: the local file was renamed), both /run cases (line_place LOCAL vs SSH), copy-relpath (no error: local root used); D133 green (pins S9 behaviour)
- [F4] fixes in slash.rs (rename refusal, arg_place "run" → line_place, copy_relpath via workspace_of) and terminal.rs (`line_place` real); rustfmt on the 3 files exit 0
- [F6] m4 done: `0 passed; 5 failed`, restored-identical. Green run found the two /run tests drove completion wrongly (a `/run` file argument completes on Tab, it lists no titles); reworked to Tab on a name unique to each place. fix1_green2: `5 passed`. m5 (arg_place "run" → new_tab_place only): both /run tests red with the review's scenario, restored-identical
- [F7] fix1_gate.sh: related 933 passed / 0 failed, remote_guard 11/11, guard exit 0, diff grep empty
- [F8] notes finished; nothing left running; target-s9 kept for the QC copy (40 GB free)
- [F5] (done) mutation m4 (slash.rs copy `qa-artifacts/S9/slash.rs.fix1.pre-mutation`, the three slash.rs fixes reverted, plus resolve_arg_at sending the old window to the pre-S9 path), then cp back + cmp

### Fixes (unstaged, on 5083eea)
1. [blocker, SEC-S1] `/rename` of a server file. Before, it renamed the LOCAL file of the same path (red run: no error, the local file was moved).
   - commands/slash.rs `rename`: when `active_file_place(app)` is not `window_place()`, it is refused first, before the doc path is read or anything is read on either side.
   - The error is `explorer.other_place` with `place_name` ("SSH: bob@devbox: this action is not available in this SSH section yet"). It is an existing key, so no new i18n key.
   - S10a routes rename per place.
2. [major, USER-13] `/run` completion place.
   - New `terminal::line_place(app)`: the same reuse decision as `type_line(.., LineTarget::Active)`. If the active tab has `term`, is running and its shell is in the foreground, the result is `start_place(tab_place(tab))`. Otherwise it is `new_tab_place`.
   - `slash::arg_place("run")` now calls it.
   - completion.rs needs no edit: its `/run` branch already goes through `arg_place(app, "run")` (completion.rs:400), so both places the review named are fixed by the one change.
3. [minor] commands/slash.rs `copy_relpath`: the root comes from `place_jobs::workspace_of(app, doc place)` (window place without a doc place).
   - A server file in no server folder gets `slash.not_in_root`.
   - In the old window and for a LOCAL file the result is unchanged (`workspace_of(window_place)` = `App.workspace`).
4. [minor, D133] An old-remote-window `/save-as` test. No code change: it pins behaviour S9 already has.

### Deviation (outside the row)
- crates/vr-ide/src/commands/terminal.rs: one function `line_place` added (review finding 2 asked for it; terminal.rs belongs to S5/S10b). `type_line` is unchanged. The two use the same predicate. They are not merged into a shared helper, so that only one function is added.

### B5 exception D133 (declared)
- In the old remote window, `/save-as` resolves the typed path with `resolve_arg_at(window place)`:
  - `~` is the server home, not this machine's `$HOME`.
  - `~user` is refused (`rconnect.tilde_user`).
  - A relative path with no server folder starts from the server home.
- Before S9: `~` was the local `$HOME`, and a relative path was joined to `work_dir()`.
- This is a deliberate exception to B5 neutrality (SEC-R8: a typed `~` in a server dialog must not mean this machine), recorded as D133 in decisions.md.
- Test: `slash_tests::old_remote_window_save_as_takes_tilde_and_base_from_the_server_home`. It uses `become_remote` with a testkit server whose HostInfo home is `/srv-home/bob`, so it differs from the local `$HOME`.

### Tests added (slash_tests.rs)
- `rename_of_a_server_file_renames_nothing_on_this_disk`: the error names the place. `W/local-only.txt` stays and no local `x.txt` exists. The server folder has no `x.txt` and keeps its entry count. The tab keeps its path.
- `run_completion_follows_the_server_shell_it_types_into`: a LOCAL doc in the editor and an idle server shell as the active tab. `line_place` gives SSH, `/run cat lo`+Tab is unchanged, and `/run cat se`+Tab gives `server-only.txt `.
- `run_completion_follows_the_local_shell_it_types_into`: the reverse. `/run cat se`+Tab is unchanged and `/run cat lo`+Tab gives `local-only.txt `. With the tab closed, `line_place` is the doc's place (SSH).
- `copy_relpath_of_a_server_file_uses_the_server_root`: no server root → `not_in_root` (before the fix, the local root answered `src/m.rs`). Server root `…/src` → `m.rs`.
- `old_remote_window_save_as_takes_tilde_and_base_from_the_server_home` (D133): `arg_place("save-as")` is the window place. `~/x`, `~` and `x` resolve under the server home, `/abs/y` is kept, and `/save-as ~alice/x` is refused with `rconnect.tilde_user`, keeping the text.

### Commands run (CARGO_TARGET_DIR=target-s9, all through run-heavy.sh; scripts/logs in qa-artifacts/S9/)
- fix1_red.sh → fix1_red.log (pre-fix code, `line_place` a stub returning `new_tab_place`): `1 passed; 4 failed`.
  - rename: `left: None right: Some("SSH: bob@devbox: …")`
  - both /run cases: the `line_place` asserts `left: PlaceId(0) right: PlaceId(1)` and the reverse
  - copy-relpath: `left: None right: Some("…/src/m.rs is not inside a workspace folder")`
  - D133: ok
- m4 → fix1_m4.log: `0 passed; 5 failed`.
  - D133: `left: "/home/<user>/x" right: "/srv-home/bob/x"`
  - cp back, cmp → `restored-identical`
- fix1_green.log: the 2 /run tests failed because they read the titles (a `/run` file argument completes on Tab). The tests were reworked; no code change.
- fix1_green2.log: `5 passed; 0 failed`.
- m5 (copy `slash.rs.fix1m5.pre-mutation`; only `arg_place("run")` → `new_tab_place`) → fix1_m5.log: `3 passed; 2 failed`.
  - `left: "/run cat local-only.txt " right: "/run cat lo"` (local names for a server shell)
  - `left: "/run cat server-only.txt " right: "/run cat se"`
  - cp back, cmp → `restored-identical`
- rustfmt --edition 2024 on slash.rs, terminal.rs and slash_tests.rs → exit 0.
- fix1_gate.sh → fix1_gate.log:
  - related `slash_tests:: ssh_tests:: completion_tests:: welcome_tests commands::team:: place explorer workspace remote_ config_reload i18n terminal` → `933 passed; 0 failed; 3 ignored`
  - `--test remote_guard` → `11 passed; 0 failed … 142.16s`
  - `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile`, guard exit 0
  - `git diff | grep -nE '\|\| true|&& false'` → empty (exit 1)

### i18n
- No new key (rename reuses `explorer.other_place`; D133 uses `rconnect.tilde_user`).

### Fix round 1 rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-13 "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | pass | the `/run` completion place is picked by code (`line_place`) with the rule `type_line` itself uses, so the listed folder is the one the line runs on. Rename and copy-relpath pick their place from the doc's place. Nothing is asked of the user or a model |
| SEC-S1 (place confusion) | pass | `/rename` refuses a server file before any read (red: local file renamed). `/run` never lists one place's names for another place's shell (m5 red). copy-relpath uses the doc place's roots |
| SEC-S2 (cross-place keys) | pass | copy-relpath roots keyed by the doc's place; the rest unchanged from the round |
| SEC-S6 | pass | unchanged; `ssh_tests::ssh_base_ignores_server_doc` in the green related set |
| B5 (behaviour-neutral on master) | pass with declared exception D133 | rename refusal only when the file's place ≠ window place (never in the old window or in a window without places); copy-relpath and `line_place` give the old results in the old window (`start_place` maps LOCAL → window place); remote_guard 11/11; place_tests green |
| D133 (old window /save-as exception) | pass | recorded above; the test is red under m4 (`/home/<user>/x` vs `/srv-home/bob/x`) |
| BASE-1 | pass | slash.rs and slash_tests.rs in the row; terminal.rs one function, named under Deviation |
| BASE-3 / BASE-51 | pass | test-first red run, then m4/m5 from copies, cp back, cmp restored-identical |
| BASE-4 | pass | trimmed real output above |
| BASE-5 / COST-1 | pass | every cargo run through run-heavy.sh, in the background |
| BASE-10 / COST-10 | pass | the related set as briefed plus remote_guard |
| BASE-14 / COST-3 | pass | background tasks, no polling or sleep loops |
| BASE-15 / COST-9 | pass | nothing killed; nothing left running |
| BASE-16 | pass | reused `active_file_place`, `place_name`, `explorer.other_place`, `place_jobs::workspace_of`, `start_place`, `tab_place`, `new_tab_place` |
| BASE-19 | pass | progress lines F1–F8 |
| BASE-24 | pass | unstaged, nothing committed |
| BASE-25 | pass | guard exit 0 |
| BASE-35 | pass | English code and comments, no AI attribution |
| COST-8 | pass | code and notes edited with Edit/Write; rustfmt as formatter |
| COST-22 / BASE-54 | pass | output in target-s9 only, kept for QC; 40 GB free |
| D125 | pass | no account, ssh or state store read (run-heavy.sh only executed) |
| i18n route (§6) | n-a | no new key |

## QC adoption and merge check
- Applied qc_s9.patch (paths rewritten) to crates/vr-ide/src/slash_tests.rs; module renamed `same_path_decoys`, `#[ignore]` removed, debug eprintln dropped. 5 tests pass.
- fmt --check ok; clippy --workspace --all-targets -D warnings ok; remote_guard 13 passed.
- lib: 2433 passed, 2 failed: ai::team::tests::team_cleanup_reads_processes_only_under_the_exclusive_lock and team_cleanup_unlinks_a_symlink_and_leaves_its_target. Module ai/team untouched by S9 (changed.txt); both pass alone (known load flake). No terminal_tests failures.
- i18n: slash.ws_remove_other_place present in en/vi; i18n tests pass.
- `|| true` / `&& false` grep on diff: empty. Logs: qa-artifacts/S9/merge/.
