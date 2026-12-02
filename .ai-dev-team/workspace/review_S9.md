# Review S9 — commands per place (team/s9 @ 5083eea, base 93f3d7f)

Verdict: **CHANGES_REQUESTED**

## Findings

1. [blocker | security high, CWE-706 place confusion, SEC-S1] crates/vr-ide/src/commands/slash.rs:1426-1434 — `/rename` writes this disk for a server file.
   Data path: active doc path (an SSH place's file) → `app.workspace.root_of(&path)` (LOCAL roots) → `explorer::rename_in` → `rename_then` → `app.fs().rename` (explorer.rs:2074, the local fs in a local window).
   Scenario: local window with root `/home/bob/p`; the SSH place `bob@devbox` serves `/home/bob/p` too; the active tab is the server's `/home/bob/p/a.rs`; `/rename b.rs` → the local `/home/bob/p/a.rs` is renamed, and the server file is not. `/rename` is `Placed`, so nothing refuses it. It can be reached once SSH places can be created (S10a). The S9 row owns slash.rs.
   Fix: in `rename`, when `active_file_place(app)` is `Some(p)` and `p != app.window_place()`, refuse before anything is read (`explorer::refuse_other_place(app, p)` or an `Err` that names `place_name`), until S10a routes rename per place. Add a `slash_tests` case on `placed()`: server file active, `/rename x.txt` → `W/local-only.txt` still exists locally and no `x.txt` exists.

2. [major | SEC-S1] crates/vr-ide/src/commands/slash.rs:846 (`arg_place` "run") and completion.rs:400-401 — `/run` completes from the wrong place.
   Completion uses `new_tab_place` (the active place). `/run` itself types into the active terminal tab whenever that tab runs a shell in the foreground (terminal.rs:1846-1853).
   Scenario A: palette opened from the editor; a LOCAL doc is active; the active terminal tab is a server shell. `/run cat sr<Tab>` lists this disk's folder for a line that runs on the server, so local file names go into a server command.
   Scenario B: the reverse case, where server names are completed for a local shell.
   The code picks the place, but from the wrong rule (USER-13).
   Fix: add `terminal::line_place(app)` that mirrors `type_line`'s reuse decision: a running active tab with its shell in the foreground gives `app.tab_place(tab)` (through `start_place`), otherwise `new_tab_place`. Use it in `arg_place("run")`. Test both mismatched combinations.

3. [minor] crates/vr-ide/src/commands/slash.rs:1458-1465 — `/copy-relpath` of a server file is computed against LOCAL roots (`app.workspace.root_of`). The result is wrong text, for example `p/a` instead of `a`. No disk is touched.
   Fix: use `place_jobs::workspace_of(app, doc_place)`, or carry it to S10a.

4. [minor | B5] crates/vr-ide/src/commands/slash.rs:1153 + 909-934 — the old remote window's `/save-as` changes on master, undeclared:
   - Before: `resolve_arg` (`~` = this machine's `$HOME`, joined as a server path).
   - Now: `resolve_arg_at(window place)`: `~` is the server home, `~user` is refused, and the base falls back to the server home instead of the local home.
   The change is correct (it is a SEC-R8 fix), but the notes claim B5 neutrality and no old-window test pins it.
   Fix: record it as a deliberate B5 exception in the notes and decisions. Add one remote-window test: `/save-as ~/x` → server home `/x`.

5. [minor, board] Deferral 3 (quit count) is handed to S10b, but S10b's file list (plan line 153) does not include `commands/app.rs`. Without that file the work has no owner.
   Fix: the leader adds `commands/app.rs` (quit) to S10b's row.

## Questions judged
1. Routing:
   - `active_base`: LOCAL views only. Correct.
   - `remove_folder`: compares `row.place` with `explorer.place`. Correct.
   - Completion cache: keyed by (place, dir) through `is_of` everywhere (cached_listing, prepare, path_candidates); m3 proves it.
   - `~`: resolves through `home_of(place)`.
   - `~user` on a server is refused, and `split_path_arg` lists nothing for it.
   - `/save-as`: the stat only runs when `place.is_local()`.
   - `/ws remove` without a name: refused for another place's file. In the old window `doc_place` is the window place, so nothing is refused (neutral).
   - `import_board`: refused through `allowed_at(rule, active_place())`.
2. Remaining paths that cross places: findings 1 (write) and 2 (list). `/ssh` completion is LOCAL by design. `/ai @` is gated.
3. B5: no sections behaves as before: `place_base(LOCAL)` returns `work_dir()`, `ws_path` is unchanged, and the old window's listing stays empty. The exception is finding 4.
4. Deferrals:
   - PLAIN_SSH → S10a (B5, place_tests). Justified.
   - config_reload → S10a: app.rs callers :1034/:1091/:2074. Justified by row ownership; S10a's file list should name these app.rs callers.
   - Quit → S10b. Justified (lifecycle `ask_leave`); see finding 5.
   - Welcome → nothing left for S9. S10a drops the old-window hiding. The lock test is fine.
   - Add Folder picker per place → S10a (app_workspace.rs, routing-table row). Justified.
5. `RemoteOk`→`Placed`: the plan names it, and no references are left. The place.rs one-liner is forced by the rename. Making `refuse_other_place` `pub(crate)` is reuse (BASE-16). Both are acceptable.
6. Tests:
   - m1–m3 red logs match (6, 3 and 1 failures at the asserted lines).
   - run5 had 807 passing and 1 failing (the i18n key, since merged).
   - remote_guard: 11/11.
   - The `|| true` / `&& false` grep is empty.
7. i18n: the en and vi texts are correct. `{place}` matches `("place", place_name(..))` at slash.rs:1270.

## Files read
- commands/completion.rs, commands/explorer.rs, commands/slash.rs, commands/ssh.rs, commands/team.rs, commands/workspace.rs, i18n/en.toml, i18n/vi.toml, place.rs, place_table.rs, slash_tests.rs, ssh_tests.rs, ui/tests/welcome_tests.rs: read
- Callers and callees followed: places.rs (`window_place`, `active_place`), commands/file.rs (`doc_place`, `typed_place`), terminal.rs (`new_tab_place`, `type_line`), place_jobs.rs (`workspace_of`), app.rs (`active_root`, `work_dir`, `resolve`, `add_doc`), explorer.rs (`rename_then`), vr-fs place.rs (`children`), commands/app.rs (quit)

## Rule check S9
| Rule | Status | Evidence |
|---|---|---|
| USER-13 | fail | finding 2 (`/run` place picked by the wrong rule) |
| SEC-S1 | fail | findings 1 and 2 |
| SEC-S2 | pass | remove_folder row place check; `/ws remove` refusal; listing keyed by place (m1/m3) |
| SEC-S3 | pass | team import refused while SSH is active; `/ai @` gated |
| SEC-S6 / B3 | pass | `ssh_base_ignores_server_doc`, red under m1 |
| B5 | pass (with finding 4) | place_allows untouched; remote_guard 11/11 |
| BASE-1 | pass | two declared one-line edits outside the row |
| BASE-3 / BASE-51 | pass | m1–m3 logs |
| BASE-16 | pass | reuse table; capabilities line |
| BASE-4 / BASE-25 | pass | run5 log; guard exit 0 |
| i18n §6 | pass | key merged; placeholder matches |
