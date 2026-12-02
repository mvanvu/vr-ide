# Review S9 fix round 1 (team/s9 @ 7680375)

Verdict: **APPROVED**

## Earlier findings
1. [blocker, SEC-S1] `/rename`: **fixed**. slash.rs:1430-1432 refuses with `explorer.other_place` when `active_file_place != window_place`. The check runs before `active_file`, before `workspace.root_of` and before any fs call. In the old window and in a window without places, `doc_place` is the window place, so nothing is refused (B5). The test sets a server place on the doc whose path is `W/local-only.txt`. It asserts that the local file stays, that no `x.txt` exists on either side, that the server entry count does not change and that the tab path is kept. Red on the pre-fix code: `left: None` (fix1_red.log).
2. [major, USER-13] `/run` place: **fixed**. `terminal::line_place` (terminal.rs:676-685) uses the same predicate as `type_line` (terminal.rs:1860-1867): the active tab with `term.is_some() && running()` is reused only when `shell_in_foreground()`. Otherwise `add_tab` starts a new tab on `new_tab_place`, and `line_place` returns that same place. `start_place(tab_place(tab))` keeps the old-window LOCAL→window mapping. Completion reaches it through `arg_place("run")` (completion.rs:401). The other `arg_place` callers (slash.rs:995/1020/1154) are only reached for `/run` through the same match arm. Both mismatched combinations are tested at the completion level. m5 (only `arg_place("run")` reverted) turns both red with the review's scenario (`/run cat local-only.txt ` for a server shell).
3. [minor] `/copy-relpath`: **fixed**. It goes through `place_jobs::workspace_of(app, doc place)`. In the old window and for local files the result is unchanged. Tests cover both the no-server-root error and the server-root case (`m.rs`).
4. [minor, B5] **fixed**. D133 is recorded in decisions.md:323. The test `old_remote_window_save_as_takes_tilde_and_base_from_the_server_home` pins `~`, `~/x`, the relative base, absolute paths and the `~alice` refusal. Under m4 it fails with `left: "/home/<user>/x" right: "/srv-home/bob/x"`.
5. [minor, board] The leader updated S10b's file list (02_tasks.md:1006). There is nothing to check in the code.

## SEC-S1 sweep: slash commands on the active file
The slash commands that exist are listed in place_table.rs `SLASH`. There is no `/reveal`, `/delete`, `/duplicate` or `/open-folder` slash command.
- `/save-as`: `typed_place`; the stat runs only for local places (round 0).
- `/reload-file`: goes to `file.reload` → `reload_doc`. A server doc goes to `place_jobs::reload_remote` (file.rs:864).
- `/rename`: refused (above).
- `/copy-path`: only copies text.
- `/copy-relpath`: per place (above).
- `/recent`: LocalOnly.
- `/hidden`, `/ignored`: explorer flags.
- `/ws *`: judged in round 0.
- Text commands: buffer only.
No other path from a server file to LOCAL roots or `app.fs()` was found.

## Red proofs
- fix1_red.log: `1 passed; 4 failed` on the pre-fix code. D133 is green there, as expected, because it pins S9 behaviour.
- fix1_m4.log: `0 passed; 5 failed`.
- fix1_m5.log: `3 passed; 2 failed`.
- fix1_green2.log: `5 passed`.
- fix1_gate.log: related tests 933/0, remote_guard 11/0, guard exit 0.
- Process note, no finding: the `/run` tests were reworked after the red and m4 runs, because those runs failed at the first `line_place` assert or on the old title asserts. The final completion asserts were proven red by m5. This is sufficient.
- `git show 7680375 | grep -nE '\|\| true|&& false'`: empty (exit 1).

## Findings
None.

## Files read
- crates/vr-ide/src/commands/slash.rs: read
- crates/vr-ide/src/commands/terminal.rs: read
- crates/vr-ide/src/slash_tests.rs: read
- Followed:
  - terminal.rs: `type_line`, `add_tab`, `start_place`
  - places.rs: `tab_place`
  - slash.rs: `active_file_place`, `place_name`, handlers listed above
  - file.rs: `reload_doc`
  - place_table.rs: `SLASH`
  - slash_tests.rs: `placed`, `on_place`

## Rule check S9 (fix round 1)
| Rule | Status | Evidence |
|---|---|---|
| USER-13 | pass | `/run` place decided by code with `type_line`'s own rule; m5 red |
| SEC-S1 | pass | rename refused before any read; sweep above finds no other path |
| SEC-S2 | pass | copy-relpath roots keyed by doc place |
| B5 / D133 | pass | declared exception, pinned test red under m4; remote_guard 11/11 |
| BASE-1 | pass | terminal.rs `line_place` declared as a deviation; asked for by the review |
| BASE-3 / BASE-51 | pass | fix1_red, m4, m5 logs; restored-identical recorded |
| BASE-4 / BASE-25 | pass | fix1_gate.log |
| BASE-16 | pass | reuses `active_file_place`, `place_name`, `workspace_of`, `start_place`, existing i18n keys |
