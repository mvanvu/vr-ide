## QC FIX5-AG — QC_PASS
Code state: uncommitted diff of `.worktrees/fix5-ag`. Code review and checks by reading the diff, greps and the developer's logs; no test was rerun. The running binary is walked in the final QC.

## Files read
| File | State |
|---|---|
| crates/vr-config/defaults/keymap.toml | read |
| crates/vr-config/defaults/settings.toml | read |
| crates/vr-config/src/lib.rs | read |
| crates/vr-config/src/settings.rs | read |
| crates/vr-config/tests/config.rs | read |
| crates/vr-ide/src/app_tests.rs | read |
| crates/vr-ide/src/commands/terminal.rs | read |
| crates/vr-ide/src/i18n/en.toml | read |
| crates/vr-ide/src/i18n/vi.toml | read |
| crates/vr-ide/src/place_audit_tests.rs | read |
| crates/vr-ide/src/place_table.rs | read |
| crates/vr-ide/src/remote_terminal_tests.rs | read |
| crates/vr-ide/src/terminal_tests.rs | read |
| crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_40x12.snap | read |
| crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_80x24.snap | read |
| docs/configuration.md | read |
| docs/keymap.md | read |
| docs/usage.md | read |

## Findings
blocker: none. major: none. minor: none.

## Checks
| Check | Result |
|---|---|
| Everything gone | `git grep -i` over the worktree (without .ai-dev-team) for the command, struct, setting, key, function names and en/vi labels: no hit for the feature. Remaining hits are unrelated (ssh ForwardAgent, gpg-agent, test strings "agent", a key-mapping test that names ctrl+shift+a as a key press). |
| Nothing still used was removed | `add_placed_tab`, `local_tab_dir`, `server_tab_dir`, `new_tab_place` keep other callers; the developer's clippy run is clean. |
| Deleted tests (terminal_tests.rs, 7) | agent opens a tab / key runs it / focuses the running tab / runs with arguments / not-found message / does not reuse an exited tab: each tests only the removed command. Home-folder fallback: still covered by empty_workspace_tests.rs `run_without_a_folder_types_into_a_terminal_in_the_home_folder`. |
| Deleted test (remote_terminal_tests.rs, 1) | agent-only; server shell in the place's folder stays covered by `remote_terminal_new_tab_runs_the_servers_shell_in_the_workspace_folder`. |
| Deleted tests (settings.rs, 5) | tested only `agent.command` (default, read, validation, length, unknown sub-key). The sub-key warning path stays covered by the `remote.instal` test. |
| Old settings with `[agent]` | `Settings::load`: a top key not in the defaults gives one `UnknownSetting` ("agent") and is skipped; other settings apply. Covered in general form by `an_unknown_table_warns_once_and_keeps_the_other_settings` (seen red in red.log). |
| Old user keymap binding `terminal.agent` | the usual `UnknownCommand` warning from `Keymap::validate` (read, not run). |
| ctrl+shift+a, editor | no binding in the editor or global context; `handle_builtin_key` inserts a character only without ctrl, so nothing happens. |
| ctrl+shift+a, focused terminal | no terminal binding (no global fallback there); `encode_key` sends ^A (0x01) to the program. |
| place_audit count 3 -> 2 | correct: 2 `place: own-place` lines remain in commands/terminal.rs; the third was in the removed `open_agent`. |

## Rule check
| Rule | Result | Evidence |
|---|---|---|
| AC-3 | pass | greps and code reading above; audit.log 56 passed, config.log 40+28+8 passed |
| USER-22 | pass | zero hits for the removed feature in code, tests, i18n, docs, README; no stub or clean-up code kept |
| BASE-1 | pass | diff is the removal, its tests, docs, two snapshots, one audit count, one regression test |
| BASE-2 | pass | no contract change |
| BASE-6 | pass | no comment added; two shortened |
| BASE-7 | pass | nothing committed |
| BASE-8 | pass | no dependency change |
| BASE-9 | pass | no input or entry point added |
| BASE-12 | pass | diff is inside the repository |
| BASE-16 | pass | the existing unknown-setting warning is used, nothing added |
| BASE-20 | pass | grep of all names, no built-up name found; palette, place table and i18n entries removed |
| BASE-21 | pass | notes and logs hold test output only |
| BASE-23 | pass | command, both key sections, palette, settings and docs removed |
| BASE-25 | pass | notes: fmt check and clippy `-D warnings` exit 0 |
| BASE-32 | pass | the diff follows AC-3 and USER-22 |
| BASE-35 | pass | USER-22 already recorded |
| BASE-45 | pass | AC-3 is in 01_spec-fix5.md |
| BASE-46 | pass | verdict names the uncommitted worktree diff |
| BASE-56 | pass | deletions plus one regression test |
| BASE-22, 26, 27, 28, 30, 33, 36, 37, 39, 42, 44, 47, 48, 53, 55 | n-a | no new name, rewrite, shared data, third-party code, record, outside system, app scope change, runtime defect, schema, test setting, fake adapter, computed value, machine-state claim, stored server value or new screen flow |

QC_PASS

## Shared walk on e14b85d0 — QC_PASS (last two points added)
Binary: `.worktrees/fix5-int/target/release/vr-ide` (commit e14b85d0, file time 2026-12-23 03:42:59, sha256 897730c6…). Harness: `qa-artifacts/FIX5-qc/flows.py`; logs and screen dumps in `qa-artifacts/FIX5-qc/logs/`.
Flows 1, 2, 5, 6 ran on that file. Flows 3, 3b, 4, 4b, 7 ran on a byte-identical copy with `dist/server/x86_64-unknown-linux-musl/vr-server` (sha256 407ad696…, the compiled hash) in `server/<triple>/` beside it (copy removed afterwards). SSH is the suite's fake ssh, not a real sshd.

| Flow | Result | Note |
|---|---|---|
| 1 | PASS, 19 checks | real window, private compositor |
| 2 | PASS, 5 | old `[agent]` settings file |
| 3 / 3b | PASS 35 / PASS 5 | OSC 22 shape in `--tui` |
| 4 / 4b | PASS 16 / PASS 15 | fake ssh |
| 5 / 6 / 7 | PASS 17 / 4 / 7 | |
| 3c | PASS 5 | release binary as built, two workspace folders |
| copyfail | notice seen | release binary as built, real window, private compositor and PipeWire (policy-only WirePlumber, no device monitors) |

| Criterion | Result | Evidence |
|---|---|---|
| AC-1 | pass | flow1 P1 `from-osc52`; flow7: write leaves the app from a local and an SSH terminal, read never answered nor forwarded. Size bound not walked (`MAX_COPY`, vr-term) |
| AC-2 | pass | flow1 S1-S9, P2-P4, X1-X4, text read back from the display. Failed copy (`copyfail.py`: window on Wayland with a `DISPLAY` nobody serves, so the X11-only clipboard is unreachable): a drag copy shows "Terminal: copy failed: the system clipboard is not available; copied inside vr-ide only", clipboard stays empty (`logs/copyfail-drag.png`). ctrl+shift+c alone was not isolated (dismissing the notice clears the selection; test `every_copy_that_fails_says_so_once`, not rerun). `--tui` without a display copies by OSC 52, which has no failure to force from outside |
| AC-3 | pass | flow2; grep of `crates`, `docs`, `README.md` for `terminal.agent`, `Agent: Open`, `[agent]`, `ctrl+shift+a`: only generic key-chord tests and a comment |
| AC-4 | pass | flow3/3b: tabs, x, +, tree and header rows, welcome lines and buttons, dialog and question buttons, menu and palette rows, search result, notice, SSH rows and Retry, link with ctrl; text areas, disabled menu row and targets behind a dialog or menu have no hand; panel divider resizes. No status bar part has a click action here. Shape read from OSC 22, not from a window |
| AC-5 | pass | flow4: question once, nothing reconnects in 10 s, Not now keeps document and unsaved text, Retry and Reconnect work, short stall asks nothing |
| AC-6 | pass | flow5 at 80x24 and 120x40 |
| AC-7 | pass | flow6 at 120x40 and 160x50 |
| AC-8 | pass | flow4: second tab adds one shell only; closing it ends that shell, one master and helper stay |

| Decision | Result | Evidence |
|---|---|---|
| D-FIX5-1 | pass | flow7 |
| D-FIX5-3 | pass | 3b: Explorer header rows `WORKSPACES`, `SSH` show the hand. 3c (two repositories, each with a staged, changed and untracked file): the Changes folder header rows and all file rows show the hand; the `CHANGES` title row, which selects nothing, has none. The list has no staged / changes / untracked sections: its only section headers are folder names, drawn with two or more folders |
| D-FIX5-4 | pass | flow4 |
| D-FIX5-5 | pass | 4b: no `proj` row with the question open, after Not now and while `reconnecting (1/3)`; expanded `sub` is back after the reconnect |
| D-FIX5-6 | pass | flow4: Reconnect calls go to `dev@example.com` after the edit |
| D-FIX5-8 | pass | flow1 X4 |
| D-FIX5-12 | pass | flow4 and 4b: row says `dev@example.com` after edit and Reconnect; Details while down says "connection to example.com" after a second edit. A connected place has no Details entry. `connection edited · Connect` and the missing-secret text need a keyring: not run |
| D-FIX5-13 (KEY) | pass | 4b: `ssh-keygen -R example.com`, unchanged after the connection is edited to another host. IPv6, HostKeyAlias and the removed-connection secret not walked (tests `the_removal_command_names_the_key_ssh_refused`, `a_typed_secret_of_a_removed_connection_is_not_kept`, not rerun) |
| D-FIX5-15 | pass | 4b: with `Offending ED25519 key in /nonexistent/other_known_hosts:3`, no command, only `[Close]` |
| SAVE | pass | 4b: saved file, link killed, reconnected: no question, next save lands. With unsaved text and a real server change: "File Changed on Disk" on save, server file unchanged before and after Esc. A clean document just takes the new server text |

Defects: none.

Notes (not defects):
- A release binary run straight from `target/release/` cannot use an SSH place with a fresh server ("server not supported · Details": "this vr-ide build carries no remote helper"): release builds look for the helper beside the binary or in `../share/vr-ide/server`, only debug builds read `dist/`. A hand test of this file needs the helper beside it, or an installed build.
- Harness mistakes fixed during the run, none a product failure: a tree selector matched `inner.txt`; a "changed on server" case had no unsaved text; a branch status part was expected to show a hand.

## Rule check TFIX5-QC
| Rule | Result | Evidence |
|---|---|---|
| BASE-5 | n-o | the walk was started directly with python3 as the brief set it, not through `run-heavy.sh`; no build or test suite ran; rig processes stopped |
| BASE-14, 15 | pass | background tasks waited by notification; only the harness's own processes stopped |
| BASE-18 | pass | no agent spawned |
| BASE-21 | pass | no secret used; fake host names only |
| BASE-30 | pass | the run copy of the binary removed; rig folders stay as evidence |
| BASE-44 | pass | SSH results are stated as fake-ssh results |
| BASE-46 | pass | commit, file time and sha256 above |
| BASE-50, 54 | pass | only files under `qa-artifacts/FIX5-qc/` and this report written |
| COST-13, 19 | pass | one flow script, extended with flows 3b and 4b |
| COST-20 | pass | only the failed or new flows were rerun |

## QC2, real sshd — QC_PASS
Code: master 0deb2b8a (product code 5aedb836). Binary: `cargo build --release --locked -p vr-ide` in the main tree, sha256 897730c6… (same as the earlier QC binary), run as `vr-ide --tui` with `dist/server` helpers beside it.
Environment: one container per flow, `--network none`, image `vr-ide-ci-test` plus gnome-keyring, libsecret-tools, dbus (`FIX5-qc2/ctx/Dockerfile`); sshd on port 2222 (IPv4 and IPv6), app as `ubuntu` with HOME from the password database, private D-Bus session and keyring. Scripts `qa-artifacts/FIX5-qc2/{run.sh,entry.sh,flows2.py}`, screens in `FIX5-qc2/logs/flow<n>.log`. Run: `bash run.sh 1 2 3 4a 4b 5`.

| Flow | Result | Evidence (screen text) |
|---|---|---|
| 1 edit while live, then drop | pass (14 checks) | after Save of host 127.0.0.2 the row stays `web  ubuntu@127.0.0.1`; drop: `[Reconnect] [Not now]`, notice `1 terminal on ubuntu@127.0.0.1:2222 ended: connection lost`; after Reconnect row `connection edited · Connect`, Details `This saved connection was edited, and vr-ide did not sign in with the old details. Choose Connect...`; Connect: `SSH  web  ubuntu@127.0.0.2:2222` |
| 2 secret gone from the keyring | pass (11 checks) | after `secret-tool clear` and Reconnect: row `no saved password · Connect`, no dialog on its own; Details `vr-ide has no saved password to sign in to 127.0.0.1 again. Choose Connect to enter it.`; Connect asks the password and connects |
| 3 changed key, `[::1]`:2222 | pass (6 checks) | Details `ssh-keygen -R '[::1]:2222'`; run as shown: `# Host [::1]:2222 found: line 1`, only that line removed (decoys kept); Retry: `Unknown Host Key` with the server's fingerprint; Accept connects |
| 4a HostKeyAlias | pass (6 checks) | `ssh-keygen -R qc-alias`; same removal, question and connect |
| 4b HostName differs from the saved name | pass (6 checks) | saved `web.test`, command `ssh-keygen -R '[127.0.0.1]:2222'`; same removal, question and connect |
| 5 custom UserKnownHostsFile | pass (4 checks) | body `The host key of web.test is not the one saved for it...`, only `[Close]`, no vr-ide command, both files unchanged |

Not covered: the passphrase variant of flow 2; Details of a place while it is connected (its menu has no Details entry).
Note (no defect, ui-spec S5 keeps the `ssh said:` line): ssh's own text in that line includes its `remove with: ssh-keygen -f '<file>' -R '<name>'` hint, in flow 5 too (it names the custom file); it is cut and wrapped, and is not what [Copy Command] offers.

### Rule check
| Rule | Result | Evidence |
|---|---|---|
| BASE-14/15 | pass | containers `--rm`, none left; only own containers |
| BASE-17/30 | pass | run copy of the binary and the QC2 image removed (Dockerfile kept); keyring and sshd lived only in the containers |
| BASE-24/50 | pass | no index, history or project file change |
| BASE-46 | pass | commit and sha256 above |
| USER-21/31 | pass | throwaway local names only; files under `qa-artifacts/FIX5-qc2/` |
| COST | pass | one script taking a flow list, one line per flow, at most 3 containers |
