# Review SSH2-DESIGN: UI spec 02_ui-spec-ssh2.md v1 (proxy approval, D-SSH2-2)

Reviewer: opus, in the user's place. Tools: Read, Bash (read-only), Write (this file), Skill.

## Findings

[major] S3, S3-b, S9, Components `PromptDialog.secret`, Accessibility: SEC-S2-8 fail, the secret mask shows its length
Problem: "masked `•` per char" and `[••••••••   ]` show how long the secret is. SEC-S2-8 requires a fixed-width mask
and identical snapshots for a 3-char and a 40-char secret.
Required change: a non-empty secret field always draws exactly 8 `•` and the cursor stays still. Backspace clears the
whole value. Copy and cut are refused with a notice and there is no undo. A saved value draws `•••••••• saved (type to
replace)` with the suffix dimmed. Update S9 and the a11y line to match.

[major] S4: SEC-S2-17 fail, the host-key dialog takes the host from the prompt and the guards are missing
Problem: S4 says "Host, type and fingerprint come from ssh's prompt". SEC-S2-17 requires the host and port from the
saved entry. S4 is also missing the 500 ms input guard, "Enter does not accept", the 120 s timeout and "user-started
attempts only".
Required change: show the host and port from the store. Take only the key type and `SHA256:[A-Za-z0-9+/]{43}` from the
prompt. Ignore input for 500 ms. After 120 s, treat it as Cancel with the notice `hk_timeout`. The only keyboard way to
accept is Left or Tab to [Accept] and then Enter, and the 500 ms guard starts again on each focus move. Enter on the
default [Cancel] never accepts. The leader records this reading of SEC-S2-17. A reconnect attempt shows no dialog and
goes to the "host key unknown" state (next finding).

[major] S1 states table, S10, i18n: states that SEC requirements need are not drawn
Required change: add a row state (`!`, with its main action), a notice and en+vi keys for each of these:
- host key unknown · Connect (SEC-S2-17/19)
- keyring locked · Retry. The timeout is 30 s, not 20 s. S9 opens only for an attempt the user started, and an
  automatic attempt goes to this state (SEC-S2-6/19).
- saved password no longer matches · Edit (SEC-S2-9)
- invalid entry · Edit or Remove, plus one error line when the store file is refused (SEC-S2-1/3)
- ssh older than 8.4 (SEC-S2-13)
- connecting in another window (SEC-S2-19)
- server asked for a one-time code or other input vr-ide cannot answer · Details, and the same for a jump host that
  asks for a password ("use a terminal") (SEC-S2-16)
- the store line `kept until vr-ide closes` when there is no session keyring (SEC-S2-7)
- the notice for the 17th terminal tab (SEC-S2-30)
- reload guard text alongside quit_one and quit_many (SEC-S2-22)

[major] F2, S3-b, `note_secret_dropped`: SEC-S2-9 fail, the binding is host and user only
Required change: the secret is dropped when host, port, user, sign-in method or key file changes. Text: `Host, port,
user or sign-in changed: enter the {secret} again.` The delete runs on Save. Cancel keeps the secret. Putting the
fields back to their old values brings back `saved`.

[major] S3-c, content set: SEC-S2-3 fail, validation does not match
Required change:
- Start folder: absolute or empty only, no `~/`. Text: `Start folder is an absolute path, or empty for the home
  folder.` The content set becomes `/home/ci-runner/apps/customer-portal`.
- Key file: `~` is expanded to an absolute path on Save.
- Host and user messages: list the real rule, which is ASCII only with no `% $ ' " \` ; / \`, whitespace or leading `-`.
- Name message: `no control or invisible characters` (this covers BIDI and zero-width).

[major] S1-h, F11, S8: "Enter, Enter" on a connected row disconnects with no question
Problem: on a connected row, Enter highlights `Disconnect`. Disconnect asks only about unsaved files, so running
programs in its 2 or more tabs end silently. Closing a single tab does ask first.
Required change: on a connected row, Enter highlights `New Terminal`. Disconnect and Remove-while-connected show one
dialog when there are unsaved files or a tab runs a program other than the shell. That dialog lists both and starts on
[Cancel].

[major] S6: keys in an SSH terminal tab are not defined (AC-13, SEC-S2-25)
Required change: add a key table for an SSH tab, both in the strip and full screen:
- `ctrl+n` opens `>_ name (n)` on the same connection, never a local shell.
- `ctrl+w` closes that tab only.
- Say what `` ctrl+` ``, `ctrl+f7`/`f8`/`f9`, `f8` (terminal.next) and `f9`/`shift+f9` (tab.next, which the terminal
  swallows) do.
- The way out with no new key (USER-5) is f1 → Explorer: Focus or Next Tab, or a click.
Update docs/keymap.md lines 128-131, 230 and 236 to match.

[minor] Q1 / A11: restored remote-only windows hide their connections
Required change: when no folder is open and at least one saved connection exists, code shows the explorer at start
with the cursor on the SSH header (USER-13). Otherwise A11 stays as is.

[minor] S1-a: `lab` breaks row rule 3
`lab  192.0.2.10` is 15 cells plus 4, which is exactly 19, so rule 3 draws it. Fix the wireframe and state that the
2-space gap counts.

[minor] S5 (uncertain): `ssh-keygen -R <alias>` misses a key stored under its HostName
The key is stored under the HostName or HostKeyAlias from `ssh -G`. When `ssh -G` reports a different host or port,
build the hint from those values, validated the same way. For host key changed, item 1 of the menu reads `Connect`. The
SEC-S2-18 check means "no accept action".

[minor] S7, `rm_secret_failed`: code picks "remove anyway" (fine under USER-13)
The text says the secret is deleted at the next start (`pending_delete`, SEC-S2-10).

[minor] S5, S3-d: SEC-S2-20
Details shows ssh's text as one line labelled `ssh said:`, at most 512 bytes, sanitized. `✗ {reason}` uses only fixed
class text.

[minor] A5, A9
An empty name whose host is already the name of another connection gets ` (2)` from code, not an error. The root
warning shows when User is left, not only on Save. Test-connection success says `as root` when ssh config supplies
root.

[minor] AC-5, AC-6, SEC-S2-6: the row shows only the short form at 80×24
The `ssh-keygen -R` hint, Retry and the store name are one Enter away (Details, the menu, the form). This is accepted.
qc checks them there, and the leader may reword the ACs.

[minor] Test seeds (USER-21)
Use `id_example`. `~/.ssh/id_ed25519` is fine as product placeholder text.

## Rulings
- Q1: changed. Show the explorer at start when there is no folder and saved connections exist (minor finding above).
- Q2: the default stands. Enter opens the menu, with `New Terminal` highlighted on a connected row.
- Q3: the default stands. Every new SSH tab opens full screen, including from `ctrl+n` inside one.
- (1) Enter opens the row menu: approved, with the disconnect finding above.
- (2) Finding SSH through ctrl+e: approved, together with Q1. The welcome screen keeps the `ctrl+e Explorer` hint and
  has no SSH entry (AC-1, USER-22).
- (3) New SSH tab full screen: approved. AC-8 and REQ-SSH2 part 5 ask for it.
- (4) Remote tabs always show `<name>:`: approved. AC-7 needs it, and the name is cut at 16 cells as SEC-S8 does today.
- (5) Root popup becomes a form warning: approved, with A5/A9.
- (6) `MenuAction::Ssh`: approved. Nothing has a string id, so palettes and user keymaps cannot reach these actions.
  Condition: the remote_guard sweep (SEC-S2-25) and the spawn allow-list (SEC-S2-26) list every `SshAction`.

## Rule check SSH2-DESIGN
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | S1-c, S1-d, Removed UI |
| AC-2 | pass | S3-a, F1 |
| AC-3 | pass | F4, F14, S9 |
| AC-4 | fail | S4: host taken from the prompt (major) |
| AC-5, AC-6 | pass | F6/S5, F7. Short forms at 80 cols (minor) |
| AC-7 | pass | S1-f, S6-b, A8 |
| AC-8 | pass | S6-a, F9 |
| AC-9 | fail | F11 ends running programs with no question (major) |
| AC-10 | pass | S1-e, S6-a lost banner |
| AC-11 | fail | F2 binding is host and user only (major) |
| AC-12 | pass | S1-g, F13 |
| AC-13 | fail | S6 keys not defined (major) |
| AC-14 | pass | Removed UI list |
| SEC-S2-1, 3 | fail | invalid-entry and store-refused states missing. `~/` start folder |
| SEC-S2-6, 7 | fail | keyring-locked state, timeout 20 s instead of 30 s, run-only line missing |
| SEC-S2-8 | fail | mask shows length |
| SEC-S2-9 | fail | binding fields and mismatch state |
| SEC-S2-10 | pass | S7. Notice wording (minor) |
| SEC-S2-13, 16, 19 | fail | too-old ssh, refused-prompt and other-window states missing |
| SEC-S2-17 | fail | S4 host source and guards |
| SEC-S2-18 | pass | S5 has no accept. Alias host (minor, uncertain) |
| SEC-S2-20 | pass | fixed class texts. Details label (minor) |
| SEC-S2-22, 30 | fail | reload text and 17th-tab notice missing |
| SEC-S2-23 | pass | S1-g, quit_one and quit_many |
| SEC-S2-24 | pass | S6-a status row from saved fields |
| SEC-S2-25 | fail | `ctrl+n` in an SSH tab not defined |
| SEC-S2-26 | pass | no command, key or slash entry. MenuAction::Ssh condition |
| USER-5 | pass | no new default key. Built-in widget keys follow the Dialogs row |
| USER-13 | pass | main action, cut forms and defaults are decided by code |
| USER-21 | pass | host.example, 192.0.2.10, project-a. Test seeds (minor) |
| USER-22 | pass | Removed UI list complete |
| i18n en+vi | fail | keys for the missing states. All other rows have en and vi and fit 19 cells |
| Fit 80×24, 160×48 | pass | widths match explorer_width at layout.rs:38. `lab` row (minor) |
| REAL-1, 2, 4, 6, 7, 8 | pass | content set, conventions, existing tokens, one glyph set |
| REAL-3, EASE-3 | pass | one-click open, rare actions in the menu |
| EASE-4 | fail | Enter, Enter disconnects with no question |
| EASE-5 | fail | remote-only window after restart (Q1) |
| DESIGN-3 | pass | spec only, nothing built |

Verdict v1: CHANGES_REQUESTED

## Round 1 re-check (spec v2, notes 04_dev_SSH2-DESIGN.md)

All 7 majors and 9 minors from v1 are fixed. I checked the new text only. The fixes opened nothing at blocker or major
level. Three new minors are listed below; the build applies them, and they do not need another design round.

### Rulings on the designer's different choices
- (a) Remove with unsaved files offers only [Save All] [Cancel]. **Approved.** Remove deletes the recovery copies, so
  a Discard there would lose the text. Disconnect → Discard is still the way to drop changes. A failed save removes
  nothing (`rm_not_saved`).
- (b) When the keyring is locked, the password typed in S9 stays in memory for that connection until vr-ide closes.
  **Approved, with the conditions in minor 1.** Nothing goes to another store, so SEC-S2-6 holds. This is the same
  exposure as the "kept until vr-ide closes" keyutils case.
- (c) A12: panel terminals are always local. **Approved.** Server shells live only as SSH tabs. A panel terminal opened
  from an SSH tab or a remote file starts in a local folder, never on the remote path, so ST-21 (a local action on the
  remote path) cannot happen. Conditions are in minor 2.
- (d) Close dialogs never show the server's process name. **Approved.** The name is server-authored (SA-6, SEC-S2-24),
  and `terminal.a_program` already exists (en.toml:480).

### Keys: §K and S6-d
- No new default key. Every key that S6-d and §K name already exists in docs/keymap.md: `shift+f8` at line 67,
  `focus.editor` f3 at line 75, the eight `[terminal]` keys at lines 128-131.
- An SSH tab keeps the existing terminal rule, so f8, f9, ctrl+e and the other globals go to the program. You leave the
  tab with f11, then f1 or a click. In `--tui` this needs no key that the terminal cannot send. USER-5: pass.
- The §K line numbers match today's file (53-56, 71, 73-74, 77, 128-133, 176, 188, 230-236).

### Text fit: §F
I recounted the new status texts in en and vi against 17 and 37 cells. All match the §F table:
- vi `kho khóa bị khóa · Thử lại` = 26 cells
- vi `cụm mật khẩu đã lưu không khớp · Sửa` = 36 cells
- vi `đang kết nối ở cửa sổ khác · Thử lại` = 36 cells
- vi store row = 37 cells
- `▸ ○ lab  192.0.2.10` = 19 cells
- S1-i at 39 cells: `saved password does not match · Edit` + indent = 38
The dialogs wrap at 60 cells. The S7 connected box is 16 rows, which fits 24.

### New minors (the build brief carries them)
[minor] S9 / F14: the in-memory secret after a locked keyring, ruling (b), SEC-S2-9 / ST-5
The spec does not say when that secret is dropped. Required change:
- It is a `Secret` (zeroized) carrying the binding digest of SEC-S2-9, checked at each grant.
- It is dropped on an auth failure, so Retry asks again instead of resending a wrong value.
- It is dropped when Save of the form changes a binding field, and on Remove.
- It is never written anywhere, and it does not change the form's store line.
- The leader adds one accepted-risk line to the threat model: "secret held in memory for the run after a locked-keyring
  ask", replacing "one grant" for this case.

[minor] A12, S6-d `f1` row, §K line 188
- The S6-d `f1` row says commands take the SSH tab's connection. It must add "except terminal-panel commands, which are
  local (A12)".
- keymap.md line 188 ("starts in the active file's workspace folder") also gets "with a remote file or an SSH tab
  active: the first local folder, else home".
- place_table lists the panel terminal commands as local with this folder rule.
- The remote_guard sweep asserts that the local terminal's cwd is never the decoy remote path.
- The leader records A12 as the SEC-S2-25 reading in decisions.md.

[minor] S9 second line, "saved secret does not match" row
Connect after the mismatch removed the secret, on a system with a Secret Service, has no S9 line. Add
`ask_kept_keyring`: `It is saved in the system keyring after it is accepted.` (vi: `Được lưu vào kho khóa của hệ
thống sau khi máy chủ chấp nhận.`). Code stores the secret only after a successful sign-in.

## Rule check SSH2-DESIGN (round 1)
| Rule | Result | Evidence |
|---|---|---|
| v1 M1 SEC-S2-8 | pass | S3 "Secret fields", `SecretInput`, S9 |
| v1 M2 SEC-S2-17 | pass | S4 sources, guard, accept path, timeout, user-started only. D-SSH2-4 |
| v1 M3 missing states | pass | S1 states table, S1-i, S1-k, S5 table, S10, §I |
| v1 M4 SEC-S2-9 | pass | S3-b binding paragraph, F2. Memory secret (minor 1) |
| v1 M5 SEC-S2-3 | pass | S3-c table, content set |
| v1 M6 Enter, Enter / Disconnect | pass | A2, S1-h, S8, S7 |
| v1 M7 SSH tab keys | pass | S6-d, §K |
| v1 minors (9) | pass | A11/S1-d, rule 3 + S1-a, S5 hint, S7 pending_delete, S5 `ssh said:`, A5/A9, QC notes, `id_example` |
| AC-1..14 | pass | flows F1-F18 map every AC. AC-13 by S6-d + A12 |
| SEC-S2-1, 3, 6, 7, 13, 16, 19, 22, 23, 30 | pass | S1-k, S1-j, F14, S3 store line, F16, S10 guards, F9 |
| SEC-S2-24 | pass | S6-a, S7 saved tab names, `terminal.a_program` |
| SEC-S2-25 | pass | S6-d, A12 (minor 2) |
| SEC-S2-26 | pass | Removed UI, MenuAction::Ssh condition kept |
| USER-5 | pass | §K and S6-d add no key. All named keys exist in keymap.md |
| USER-13 | pass | §U list |
| USER-21 | pass | host.example, 192.0.2.10, id_example, /home/user |
| USER-22 | pass | Removed UI unchanged. `rleave.*` SSH-workspace texts replaced |
| i18n en+vi | pass | §I has both columns for every new key. S9 keyring line (minor 3) |
| Fit 80×24 / 160×48 | pass | §F recounted |
| REAL-1..8, EASE-2..5 | pass | self-check reproduced. EASE-4 by S8, EASE-5 by A11 |
| DESIGN-3 | pass | spec only |

APPROVED
