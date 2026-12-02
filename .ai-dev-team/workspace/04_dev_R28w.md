# R28w notes
Files: crates/vr-ide/src/ui/welcome.rs, i18n/en.toml, i18n/vi.toml, ui/tests/welcome_tests.rs, 3 welcome_no_folder snapshots (120x40, 80x24, 40x12).
Outside the row's Files (accepted by the coordinator): crates/vr-ide/src/app.rs, 6-line `WelcomeHit::RemoteConnect => run_command("remote.connect")` arm.
Remote window: only the AI button, no local picker or SSH entry (SEC-R8).
Commands: cargo test -p vr-ide --lib -- welcome remote_connect: 124 passed, 0 failed. cargo fmt --all --check: clean. run-heavy cargo clippy --workspace --all-targets -D warnings: finished, exit 0 (BASE-25 ok).
Snapshot diff: third SSH row, buttons padded to the SSH face width; at 40x12 the "f1 Command palette" row is clipped.
Rule compliance: pass for the rules exercised, n-a for the rest.
Real --tui render (pty, throwaway HOME/state, `--tui --session`): $TEAM_WS/qa-artifacts/R28w/tui-120x40.txt and tui-80x24.txt (script render.py beside them). Both show "No folder open" with Add workspace, AI session and "SSH: Connect to Host…   ctrl+f1".
Guard run as one run-heavy command (fmt --check then clippy --workspace, exit 0).
BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings

## Round 1
Review finding 1 (major) and 2 (minor): `add_workspace_action` now refuses in a remote window through `place_allows(LOCAL_FOLDER)`, so the key, the palette command and the welcome click arm share it. `place_table.rs`: `workspace.add_workspace` is `LocalOnly("Opening a local folder")`. Notice text `place.f_local_folder` (en, vi) via `place.rs` `not_available`: "Opening a local folder is not available in an SSH workspace yet". Test: `remote_window_add_workspace_never_opens_the_local_picker` (key, palette, click arm). commands/{slash,workspace}.rs untouched.
Tests: cargo test -p vr-ide --lib -- welcome remote_connect place workspace_ui: 270 passed, 0 failed.
BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings

## Post-merge fix
`ui::tests::i18n_view_tests::vietnamese_snapshots` failed on master: the vi welcome snapshots changed (SSH row, wider buttons), and at 80x24 the padded faces pushed the key hints out of the pane ("shift+f", "ctrl+f1"). Fix in `crates/vr-ide/src/ui/welcome.rs` `action_rows`: faces are padded to the widest only when every key still fits the pane. Re-recorded `welcome_no_folder_vi_80x24` and `welcome_no_folder_vi_40x12` (new SSH row, keys intact, vi 80x24 buttons unaligned). English snapshots unchanged.
Tests: cargo test -p vr-ide --lib -- vietnamese_snapshots welcome: 84 passed; -- i18n welcome: 114 passed, 0 failed.
BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
