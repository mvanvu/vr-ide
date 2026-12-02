# Review R28w — CHANGES_REQUESTED (1 major, 1 minor)

Tools: Read, Bash (read-only git/grep), Write. Tests not re-run (notes: 124 pass).

## Findings
1. MAJOR (security, high-ish, SEC-R8) — place_table.rs:102 + app.rs:1873 + app_workspace.rs:62.
   The welcome change only hides the button. `workspace.add_workspace` is still `RemoteOk`, bound to `shift+f1`
   (keymap.toml:100) and a palette command. In a remote window shift+f1 -> run_command passes the guard ->
   add_workspace_action -> open_folder_picker builds a LOCAL picker (session::home_dir, LocalFs) and
   PickFor::OpenWorkspace -> open_folder_or_workspace opens a local folder inside the remote window.
   "The button can never open the local picker in a remote window ... key, any path" is not met.
   Fix: make the entry `LocalOnly("Add workspace")` (or guard add_workspace_action itself with `is_remote()`), plus a
   test: remote window, shift+f1 and run_command("workspace.add_workspace") leave `folder_picker` None and show the notice.
2. MINOR — app.rs:1873: `WelcomeHit::AddWorkspace => self.add_workspace_action()` bypasses the command guard
   (unlike the new arms). Unreachable now (no hit in remote), but put the guard in add_workspace_action (finding 1 fix)
   so click and key share it. The 6-line RemoteConnect arm is otherwise minimal and safe: goes through run_command,
   `remote.connect` refuses itself in a remote window (remote_connect_wiring_tests.rs:396).

## Checked, fine
- Welcome is not drawn in a remote window at all (app.rs:1388 for the monitor; actions() returns only AI there); hits empty, test covers click.
- SSH entry: `ctrl+f1` matches keymap.toml:102; click opens `/remote ` palette (test). No hit in remote window.
- Layout: faces padded to widest face (aligned columns), theme button tokens unchanged, i18n en + vi present.
- 40x12: "f1 Command palette" row clipped; acceptable (f1 is also the palette key, shown in the START list at larger sizes and the status bar still works), Go to file kept.

## Rule check R28w
| Rule | Result |
|---|---|
| REAL | pass (real render files present) |
| EASE | pass |
| AC-R1 | pass |
| SEC-R8 | FAIL — finding 1 (key/palette path opens local picker in a remote window) |

## Files read
crates/vr-ide/src/app.rs, i18n/en.toml, i18n/vi.toml, ui/welcome.rs, ui/tests/welcome_tests.rs: read; 3 snapshots: read.

## Round 1
APPROVED. Finding 1 fixed: `workspace.add_workspace` is `LocalOnly(LOCAL_FOLDER)` in place_table.rs, so the key and palette are refused by run_command. Finding 2 fixed: `add_workspace_action` carries the same `place_allows` guard, covering the click arm and any direct caller. The en/vi notice is present and mapped in `not_available`, and the test covers key, palette and direct call. Nothing new found; other `open_folder_picker` callers are untouched.

## Post-merge fix
APPROVED. `action_rows` pads faces only when widest face + 2 + widest key fits the pane, else pads nothing. Checked from the snapshots (tests not re-run). en at 120x40, 80x24 and 40x12 and vi at 40x12 stay aligned with every key intact. vi 80x24 falls back to unpadded faces (ragged key column) with no key hint clipped. The vi 40x12 snapshot drops the "f1 Bảng lệnh" row, the same accepted clipping as en.
Minor (no action needed): vi 80x24 keys are ragged because of the fallback; the pad is all-or-nothing, so "pad to the widest that fits" would keep the SSH row aligned, but this is cosmetic.
