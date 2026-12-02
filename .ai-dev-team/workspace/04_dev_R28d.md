# R28d Remote connect wiring
Worktree: .claude/worktrees/r28d (branch r28d-task, base bd15311). Side fe. Mode implement.

## Progress
- step 1: notes created; reading board row, R28a/R28c/R28s notes, reviews, spec, plan, threat model.
- step 2: read done (board, R28a/c/s notes, reviews, spec AC-R1/R2/R5/R20, TM SEC-R1/R8/R10, D31/D36/D102/D104, USER-5; code of remote/*, app.rs, app_workspace.rs, slash.rs, terminal.rs, folder_picker.rs, config_reload.rs, explorer.rs host()). ctrl+f1 free: gsettings (read-only) shows no <Control>F1 binding on ubuntu:GNOME; in REMOVED_V2 of app_tests.rs (old removal) — moves to KEYSET_V2.
- step 3: code written (terminal.rs connect_login+take_tab, place.rs target, explorer.rs host rider, connect.rs planning-close + error_text, remote_view.rs fixed width, remote/mod.rs wiring, app.rs hooks, app_workspace.rs picker+take_place, folder_picker.rs RemoteConnect+folders_of, commands/remote.rs, slash.rs /remote, place_table rows, keymap ctrl+f1, app_tests KEYSET, config_reload [remote], event_loop shutdown, i18n en/vi). Next: compile.
- step 4: tests written (remote_connect_wiring_tests.rs 15 tests; remote_connect_tests.rs riders: Esc-order held gate, planning-Esc close, one-width). Next: compile + run.
- step 5: first related run: 3 R28c snapshots changed only by the fixed width (rider), 1 new picker snapshot; login tab of an ended login closed in drain (R28c's login_exited leaves the ended tab). Snapshots regenerated once (INSTA_UPDATE=always on remote_connect).
- step 6: related run (remote_connect app folder_picker place_audit i18n slash config_reload place registry remote_explorer) 372 passed (related2.log). Fixes on the way: i18n literal keys (error_text, end_handover), place audit (import alias remote_fs, server fs), slash phase-1 list +remote. Red proof: 4 mutations (record_recent, planning close, host target, config_reload remote) -> exactly 4 target tests failed (red.log), restored + cmp. Next: e2e harness.
- step 7: e2e harness written (qa-artifacts/R28d/r28d_e2e.rs: real App + SshBackend + user-level sshd under /tmp/r28d-e2e, key auth, own ssh_config); helper build via run-heavy scripts/build-server.sh running. D104 uid-0 case: not provable here (unshare -r: 'write failed /proc/self/uid_map: Operation not permitted', kernel.apparmor_restrict_unprivileged_userns=1; no root account).
- step 8: e2e green against user-level sshd (key auth, /tmp/r28d-e2e, removed after): flow test (ctrl+f1 -> host list 'e2e  ssh config' -> Enter -> visible login tab 'SSH login: e2e' -> progress -> login hidden (1 master) -> server picker 'Open Folder on e2e' on the account home -> typed path -> ctrl+o -> window remote, target e2e, roots [.../home/proj], remote-recent 0600 'e2e\t.../home/proj', no local recent, second ctrl+f1 refused, shutdown -> no process left) e2e1.log; D104 relogin (real master killed by pid during install, MasterGone -> second visible login tab with a new pid -> install over the new master -> picker -> remote) e2e2.log. Harness removed from tests/ (cmp with qa-artifacts copy first).
- step 9: whole crate via run-heavy `cargo test -p vr-ide`: lib 1682 passed, 0 failed, 7 ignored; integration 3/4/7 (remote_guard)/4/3 passed, exit 0 (full.log). Guard exactly `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy: `Finished dev profile ... in 27.51s`, exit 0 (guard.log). Nothing left running (ps: no sshd/ssh/helper of mine; /tmp/r28d-e2e removed).
- hand-back: DONE. No staging/commits.

## Files changed (git -C .claude/worktrees/r28d diff bd15311; + 2 new files)
- crates/vr-ide/src/remote/mod.rs — RemoteUi gains `state_dir`, `handover`, hidden `login_tab`, `link`; `RemoteUi::load`; `start` refuses while a handover runs; `busy` counts the handover; wiring: `request_for` (settings → Request), `drain` (events after each tick: OpenLogin spawns a visible tab with PATH/env_remove in the state dir, HideLogin takes it out of the panel and keeps it, CloseLogin closes it wherever it is, Connected → server folder picker (`FolderPicker::with_reader` over `RemoteFs::browse`) or a recent row's folders; a login tab that ended before the master → `login_exited` + tab closed), `folder_picked` / `picker_cancelled`, folders opened on a worker (`open_root`), `open_workspace` with its questions, `take_place` (switch hook: `become_remote(RemotePlace.with_target)`, `record_recent`, link kept), cancelled switch / failure → master closed + login closed + one notice, `shutdown`.
- crates/vr-ide/src/remote/connect.rs — rider: the plan worker closes a plan whose Planned message finds no receiver (Esc during Planning); rider D102: `error_text(lang, &ConnectError)` with `rconnect.err_*` / `rconnect.step_*` keys, used by `fail()`.
- crates/vr-ide/src/ui/remote_view.rs — rider: Planning/Progress/Cancelling use one width (`progress_width`: every step at 100 %, keys, cancelling row).
- crates/vr-ide/src/app.rs — `remote_ui.load(state)` at load; `remote::drain` after `remote::tick`; the popup takes keys (before dialog/picker, also counted for the Enter settle), mouse and paste while modal.
- crates/vr-ide/src/app_workspace.rs — `show_folder_picker`; `PickFor::RemoteConnect` answered before the Cancelled early return; `take_place` hook in `switch_workspace` before `self.workspace = ws`.
- crates/vr-ide/src/folder_picker.rs — `PickFor::RemoteConnect`; `folders_of` (server listing → sorted, capped folder entries).
- crates/vr-ide/src/commands/remote.rs — `remote.connect` (SSH: Connect to Host…; opens `/remote `; in a remote window: "already connected to <target>"), `rows` (host rows → `(value, label)`, recent rows as `#n`), `slash` (`#n` or a target checked by `Target::parse`; Err keeps the palette open).
- crates/vr-ide/src/commands/slash.rs — the `/remote [host|#n]` entry only: `ArgKind::Remote` (picks from list, highlighted row runs like `/ssh`, candidates from `commands::remote::rows`, ssh config hosts read in `prepare` as for `/ssh`), `fn remote`.
- crates/vr-ide/src/commands/terminal.rs — `TermTab.connect_login` (label used by `title()`; marker of the connect's login tab); `take_tab` (close_tab now = take_tab + drop).
- crates/vr-ide/src/place.rs — `RemotePlace::{with_target, target}`, `App::remote_target()`.
- crates/vr-ide/src/commands/explorer.rs — R22 rider: `host()` names the validated target first.
- crates/vr-ide/src/config_reload.rs — a valid `[remote]` edit is applied (`old.remote != file.remote`).
- crates/vr-ide/src/event_loop.rs — one line: `remote::shutdown(app)` before the terminal shutdown (window close).
- crates/vr-ide/src/place_table.rs — rows `remote.connect` and `remote` (Any; the command refuses in a remote window itself, with the target).
- crates/vr-config/defaults/keymap.toml — `"ctrl+f1" = "remote.connect"`.
- crates/vr-ide/src/app_tests.rs — KEYSET_V2 row, ctrl+f1 out of REMOVED_V2, legacy bytes `ESC [1;5P`.
- crates/vr-ide/src/slash_tests.rs — "remote" in the phase-1 slash list.
- crates/vr-ide/src/i18n/{en,vi}.toml — `[rconnect]` +39 keys each (already, no_recent, picker_title, open_failed, step_* ×6, err_* ×29), `remote.connect` title, `remote` slash description.
- docs/keymap.md (row), docs/commands.md (table row + paragraph).
- crates/vr-ide/src/lib.rs — `mod remote_connect_wiring_tests`.
- NEW crates/vr-ide/src/remote_connect_wiring_tests.rs (15 tests) + snapshot `vr_ide__remote_connect_wiring_tests__remote_connect_wiring_server_picker_70x16.snap`.
- crates/vr-ide/src/remote_connect_tests.rs — Fake made `pub(crate)` with plan_hold / release (`Script::UntilCancelledHeld`) / prefix / login_cmd; Esc-order test now asserts closes==0 during Cancelling with the install held; new `remote_connect_esc_during_planning_closes_the_late_plan`, `remote_connect_progress_popup_keeps_one_width`; 4 snapshots re-recorded once (width only).

## Key table (USER-5 rewritten: proposed, applied)
| Command | Key | Check |
|---|---|---|
| `remote.connect` (SSH: Connect to Host…) | `ctrl+f1` | one key, no fallback; not bound elsewhere in keymap.toml; GNOME: `gsettings list-recursively` of wm/shell/media-keys/mutter keybindings has no `<Control>F1` (read only; ubuntu:GNOME); was in REMOVED_V2 (old T21 removal, no command) → now KEYSET_V2; `every_keyset_v2_key_runs_its_command` (window + legacy bytes `ESC [1;5P`) green; `--tui`: the same bytes arrive, palette `/remote` too |
| everything else | unchanged | |

## Deviations / decisions
- `commands/terminal.rs` (not on the board row): `connect_login` field and `take_tab` were needed to keep the login tab alive out of the panel (R28a design item 8). `event_loop.rs` (not on the row): one line so the window close aborts the connect (R28c contract). `slash_tests.rs`: the phase-1 list names the new slash command.
- A login tab that ended before the master is closed by the wiring (R28c's `login_exited` emits no CloseLogin because the tab already ended): Enter on an ended tab would start a local shell in it; the notice says the login ended.
- The helper reports the account's passwd home; the picker starts there (AC-R5 "server home first"). The e2e harness's sshd `SetEnv HOME` only moves its install folder.
- Window close with an established remote window: `remote::shutdown` puts the hidden login back in the panel so `terminal::shutdown` reaps it (ControlPersist=no: the master ends with it). `-O exit` and the full lifecycle stay R29.
- place audit: `use vr_remote::fs as remote_fs` (the server's file system); the plain `vr_remote::fs::` path tripped the `fs::` pattern of the local-disk audit. No local fs call was added.
- D104 case 2 (helper refusing uid 0): NOT provable here: no root account, and unprivileged user namespaces are blocked (`unshare -r id -u` → "write failed /proc/self/uid_map: Operation not permitted"; `/proc/sys/kernel/apparmor_restrict_unprivileged_userns` = 1). Needs a root-capable test host (sign-off). The client side (RootRefused → question, Cancel default, allow_root retry) is covered by the fake tests and R28c QC.
- D104 case 1 proven with the real sshd and the real login (e2e2.log); the MasterGone itself comes from a test wrapper that kills the real master by pid first (with key auth a dead master makes ssh connect directly, so the real install does not fail on its own — same finding as R28c QC).

## Tests added / commands (trimmed real output)
- `cargo test -p vr-ide --lib -- remote_connect app folder_picker place_audit i18n slash config_reload place registry remote_explorer` → `test result: ok. 372 passed; 0 failed; 1 ignored` (related2.log)
- red proof (BASE-51): copies `qa-artifacts/R28d/*.orig`; mutations record_recent removed / planning close → drop / host() target branch removed / config_reload remote branch off → failed exactly: `remote_connect_esc_during_planning_closes_the_late_plan`, `..._wiring_a_remote_window_refuses_another_connect_and_names_the_target`, `..._wiring_palette_picker_and_switch_make_the_window_remote`, `..._wiring_saving_a_valid_remote_table_applies_it` (red.log); restored, `cmp` → "restored" ×4.
- e2e (real sshd): `r28d_e2e_palette_login_progress_picker_switch_recent ... ok`, `r28d_e2e_login_needed_again_reopens_the_login_on_a_real_sshd ... ok` (e2e1.log, e2e2.log; key lines: `login tab seen: Some(("SSH login: e2e", ..)); progress seen: true`, `remote: target Some("e2e") roots ["/tmp/r28d-e2e/flow/home/proj"]`, `remote-recent (600): "e2e\t/tmp/r28d-e2e/flow/home/proj\n"`, `after close: procs []`, `login tabs seen (pids): [Some(1310687), Some(1310803)]`).
- whole crate: `test result: ok. 1682 passed; 0 failed; 7 ignored` + integration all ok (full.log). Guard: exit 0 (guard.log).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| server folder picker | folder_picker.rs `with_reader`, `Reader` | reused; `folders_of` added beside `read_folders` |
| visible login tab | commands/ssh.rs `open`, terminal `spawn_program_env`/`push_tab`/`reveal_panel` | reused |
| tab out of the panel | terminal `close_tab` | split into `take_tab` + drop |
| switch questions | `App::open_workspace` (sessions, unsaved) | reused; one hook in `switch_workspace` |
| workspace of server paths | `Workspace::single` + `add_checked` (no fs) | reused (not `from_paths`, which canonicalizes locally) |
| host list rows | R28c `remote::host_rows`, `/ssh` slash plumbing | reused |
| recent list | R28c `record_recent` / `remote_recent` | reused |
| sshd harness | qa-artifacts/R28c/qc/r28c_qc.rs | adapted (no pkill: kill by pid) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 / BASE-51 (tests, red proof) | pass | red.log 4 mutations → 4 target tests; restored, cmp ×4 |
| BASE-10 related + guards | pass | related2.log 372 passed (place_audit, remote_explorer, i18n in it); remote_guard 7 passed (full.log) |
| BASE-14 / BASE-15 / COST-9 | pass | long runs as background tasks, turn ended; only own pids killed (harness kill by pid); nothing left running |
| BASE-16 reuse | pass | Reuse table; capabilities.md line added |
| BASE-17 | pass | no install; zig/cargo-zigbuild present |
| BASE-18 | pass | no agents |
| BASE-19 notes | pass | progress lines above |
| BASE-20 removals | n-a | nothing removed (ctrl+f1 moved from REMOVED_V2 by design) |
| BASE-22 naming | pass | tests `remote_connect_wiring_*`, file beside remote_connect_tests |
| BASE-23 entry paths | pass | palette key (ctrl+f1), `/remote` typed, recent `#n`, command run in remote window: each tested |
| BASE-25 guard exact | pass | guard.log exit 0 |
| BASE-38 formatters own files | pass | rustfmt only on my files; fmt --check green |
| BASE-54 / COST-13 scratch | pass | qa-artifacts/R28d, worktree target/, /tmp/r28d-e2e (short socket path, removed); nothing in TEAM_TOOLS; harness file removed from tests/ after cmp |
| COST-8 | pass | Edit/perl edits, no python heredocs |
| COST-15 snapshots once | pass | one INSTA_UPDATE=always run on remote_connect after code final |
| REAL | pass | snapshots: server picker 70x16 (real renderer, server folders), progress popups re-recorded; e2e on a real sshd + real helper |
| EASE | pass | Esc ends every stage (popup, picker, unsaved question); popup swallows keys/mouse/paste (test); one width popup; key hint rows; host list filters; bad target keeps the palette with the message |
| AC-R1 | pass | `..._wiring_palette_picker_and_switch...`, `..._a_bad_typed_target_keeps_the_window_open...`, recent row test; e2e host list `["e2e  ssh config"]` |
| AC-R2 | pass | `..._the_login_tab_is_visible_then_kept_out_of_view`, `..._a_login_that_ends_leaves_the_window_unchanged`; e2e login tab + relogin (D104 case 1) |
| AC-R5 (picker, switch) | pass | wiring flow tests + e2e (target, roots, explorer on the server); title/status: R29 |
| AC-R20 | pass | recent remote list 0600, local recent workspaces unchanged (unit + e2e `no local recent workspace written`) |
| SEC-R1 (setting re-check) | pass | `..._a_bad_install_dir_setting_starts_nothing` (plans 0, value not echoed); settings read into the request (test) |
| SEC-R8 | pass | place_table rows; remote.connect in a remote window refused with the target; place_audit no new local call; remote_guard green |
| SEC-R10 | pass | errors via catalog text then `sanitize`; picker entries/browse errors/open errors sanitized; targets from the validator only |
| USER-5 | pass | key table above |
| D102 rider | pass | `..._every_connect_error_has_a_catalog_text`, `..._a_failure_reads_in_the_language_in_use` |
| D104 | partial | case 1 pass (e2e2.log); case 2 not provable here (no root, userns blocked) — see Deviations |
Counts: pass 31, n-a 1, partial 1 (D104 case 2: environment).

## Round 1 (review_R28d.md)
- Major (session): fixed. `session::snapshot` skips `tab.connect_login.is_some()` (covers the periodic save and save_on_quit, both call snapshot). Test `remote_connect_wiring_the_login_tab_is_not_saved_in_the_session`.
- Minor 1 (become_remote fails): fixed. `take_place` returns `bool`; `switch_workspace` returns before `self.workspace = ws` when it is false; master + login closed; one error notice `rconnect.open_failed` with `rconnect.err_place`. Test `..._a_refused_place_keeps_the_local_folders` (window made remote while the sessions question is open, Continue → roots unchanged, notice, closes==1).
- Minor 2 (exit): fixed. `remote::shutdown` takes the links of the connect (`Connect::take_link`, new), of the handover and of the remote window, and closes each with `close_now` (`-O exit` + removal of the cm folder, waited at most `CLOSE_WAIT` = 2 s); login tabs (shown or hidden) stay in or go back to the panel so `terminal::shutdown` hangs them up and reaps them. Test `..._closing_the_window_mid_login_closes_tab_and_master` now asserts closes==1 when shutdown returns and the tab is reaped by the terminal shutdown. A plan still in `ssh -G` at exit closes from its own worker (not waited).
- Minor 3: fixed. Worker gone → `rconnect.err_worker` (en "the folder check stopped unexpectedly", vi added); also `rconnect.err_place` en/vi.
- Follow-up: done (small): `place_audit_tests.rs::has` ignores `fs::` right after `vr_remote::` (the server's file system); the alias is gone (`use vr_remote::fs::RemoteFs;`); scanner test `place_audit_scanner_skips_comments_literals_and_other_names` gained that line.
## New states (round 1)
- `take_place` false: no switch; docs/sessions were already closed by the agreed switch (questions answered), the workspace stays local; quit/Esc n-a (no dialog left). Cannot happen through the UI today (connect refused in a remote window).
- `close_now`: a hung `-O exit` holds the exit at most 2 s per link (≤ 3 links); the thread is left to finish.
- Commands: related `cargo test -p vr-ide --lib -- remote_connect app folder_picker place_audit i18n slash config_reload place registry remote_explorer session` → `test result: ok. 448 passed; 0 failed; 1 ignored` (r1-related.log). Red proof: 4 mutations (session skip removed, take_place result ignored, async delayed close, audit allow removed) → 5 tests failed exactly as targeted (r1-red.log); restored, cmp ×4 "restored".
- Rule compliance round 1: BASE-3/51 pass (r1-red.log), BASE-10 pass, BASE-25 pass, AC-R2 pass (login not saved), AC-R20 pass, SEC-R8 pass (audit allow-list narrower than the alias), SEC-R24/exit pass (sync close test).
- Guard via run-heavy `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`: `Finished dev profile [unoptimized + debuginfo] target(s) in 15.95s`, exit 0 (r1-guard.log).
