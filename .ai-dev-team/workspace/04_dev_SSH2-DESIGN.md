# Dev notes SSH2-DESIGN (UI design mode, fix round 1)

Task: apply review_SSH2-DESIGN.md (CHANGES_REQUESTED: 7 majors, 9 minors, rulings Q1-Q3, points 1-6) to
`.ai-dev-team/workspace/02_ui-spec-ssh2.md`. Output: spec v2 (same file). No code, no cargo, docs/keymap.md not edited
(the required edits are listed in spec §K for the build task).

Skills used: ai-dev-team:ui-ux-design (design-gate, authentic-design, ease-of-use). Inputs read: 01_spec-ssh2.md,
02_threat-model-ssh2.md (SEC-S2-1..30), decisions D-SSH2-1..4, docs/keymap.md, user-rules.md (USER-5 rewritten,
USER-13, USER-21, USER-22), crates/vr-ide/src/i18n/en.toml (`[terminal]`, `[rleave]`, `[reload]` keys reused).

## Findings → fixes
| Finding | Section(s) | Fix |
|---|---|---|
| M1 SEC-S2-8 mask shows length | S3 "Secret fields", S3-b, S9, Components `SecretInput`, a11y | fixed 8 `•`, still cursor, Backspace/Delete clear all, no cursor moves, no undo, copy/cut refused (`secret_no_copy`), saved = `•••••••• saved (type to replace)` with dim suffix |
| M2 SEC-S2-17 host-key dialog | S4, F5, S1 state, Components `ConfirmDialog.guard/timeout`, i18n hk_* | host/port/name from the store; only type + `SHA256:[A-Za-z0-9+/]{43}` from the prompt; 500 ms guard at open and each focus move; Left/Tab to Accept then Enter is the only key path; Enter on Cancel never accepts; 120 s → Cancel + `hk_timeout`; user-started only, automatic → `host key unknown · Connect` |
| M3 missing states | S1 states table, S1-i, S1-j, S1-k, S3 store line, S5 table, S10, §I, §F | host key unknown, keyring locked (30 s; S9 user-started only), saved secret does not match, invalid entry, store refused (+ Add off), ssh < 8.4, connecting in another window, server asked for input (OTP / jump host, "use a terminal"), `kept until vr-ide closes`, 17th-tab notice, reload guard (quit/reload texts name terminals too) |
| M4 SEC-S2-9 binding | F2, S3-b, `note_secret_dropped` | binding = host, port, user, sign-in, key file; delete on Save only; Cancel keeps; restoring fields brings `saved` back |
| M5 SEC-S2-3 validation | S3-c table, content set, S3 key file row | start folder absolute or empty; `~/` key file expanded on Save; host/user messages list the real rule; name message "no control or invisible characters"; IPv6 bracket message added |
| M6 Enter, Enter disconnects | A2, S1 table (Enter-highlight column), S1-h, F11, S7, S8, Main tasks | Enter on connected row highlights New Terminal; one dialog for Disconnect / Remove-while-connected when files are unsaved or a program runs, starts on Cancel; Remove offers Save All (no Discard, since Remove deletes recovery copies) |
| M7 SSH tab keys | S6-d, A12, §K | key table for ctrl+n, ctrl+w, ctrl+`, f1, f11, ctrl+f7/f8/f9, f8, f9, globals, built-ins; way out f11 then f1 or click; keymap.md lines 53-56, 71, 73-74, 77, 128-133, 176, 188, 230, 231, 234, 236 listed |
| m Q1 | A11, S1-d, F13, EASE-5, Open questions | no folder + ≥1 saved connection → explorer shown and focused, cursor on SSH header |
| m `lab` row | truncation rule 3, S1-a, S1-b, S1-d, S1-i | gap counts (≥ 10 = 2 + 8); `▸ ◌ lab  192.0.2.10` drawn, exactly 19 |
| m S5 hint host | S5 | `ssh -G` hostkeyalias / hostname / port, validated, else store; menu item 1 `Connect` for host key changed |
| m rm_secret_failed | S7, §I | text says deleted at the next start (`pending_delete`) |
| m SEC-S2-20 | S5 `ssh said:` line, S3-d | ≤ 512 bytes, sanitized, one line, labelled; `✗` + fixed class text only |
| m A5/A9 | A5, A9, S3-c, S3-d | ` (n)` from code; root warning on leaving User; Test success `as root` + warning line |
| m AC-5/AC-6 short forms | "QC notes" section | accepted; qc checks one Enter away |
| m test seeds | content set | `id_example`; `~/.ssh/id_ed25519` only as placeholder |

## Choices that differ from the reviewer's suggested wording (same requirement met)
- Remove while connected with unsaved files offers `[Save All] [Cancel]` and no Discard: Remove deletes the recovery
  copies, so Discard there would lose the text. Disconnect → Discard first is the path to drop changes.
- Keyring-locked S9 keeps the typed secret in memory for that connection until vr-ide closes (reviewer: "S9 opens
  only for an attempt the user started"); nothing is written to another store (SEC-S2-6).
- Panel terminals are local only (A12): `` ctrl+` `` from an SSH tab starts a local terminal in the first local
  workspace folder, never on the connection. The plan must re-point remote_terminal_tests accordingly.
- The SSH tab's "Close terminal?" uses `terminal.a_program`, never the server's process name (SEC-S2-24 spirit).
- Quit guard texts gained the terminal count (SEC-S2-23 "names connections and their tabs").

## Self-check
Wireframe widths measured with a read-only script: every explorer column is 19 or 39 cells, dialog boxes are
consistent (65 / 57 / 47 / 74 wide). §F lists en and vi cell counts of every new status text; all fit 17 / 37 cells
or fall to the next form by the existing rule. No secret appears in any wireframe; fingerprint never cut.

## Open
None. Status: v2 ready for the reviewer.
