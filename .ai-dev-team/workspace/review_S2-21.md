# Review S2-21 (reviewer, design QA + test review)

Scope: `git diff 002706bf fbe1a85f` (two test files, 148 goldens). No suites run. Goldens read: all S3 variants en/vi at 80x24 (160x48 spot), S4 (80, 50, 160), S5 (changed, ssh too old, needs input jump), S7 (3 variants), S8 (2), S9 (5), S10 notices and guards.

## Findings (no blocker, no major)
[minor] ssh_dialogs_tests.rs:1253 (golden `s8_disconnect_programs_*_80x24`) — long tab names cut with no marker and lose the `(n)` suffix
Scenario: four tabs `>_ a-very-long-name-1..4` → list shows `>_ a-very-long-n, >_ a-very-long-n, >_ a-very-long-n, …`; the cut is invisible and the names are identical (also `>_` is split from its name by the wrap). Spec S8 says cut at 16 cells, S6 says cut with `…`, markers kept. The golden now locks this in.
Fix: product follow-up (S2-23): cut with `…` and keep the `(n)` marker; keep `>_ name` unbreakable; then regenerate this golden once.

[minor] snapshots `s5_changed_*`, `s3d_ok_root_*` — spec indents differ
Scenario: S5 spec draws `ssh said: @@@…` on one line and the command indented 2 cells; the build puts `ssh said:` on its own line and the command flush left. S3-d spec indents the root warning 2 cells; the build does not. Not cut, not clipped.
Fix: product follow-up or amend the UI spec to the build (D-SSH2-60 style); decide once.

[minor] ssh_form_tests.rs snapshot_validation / ssh_dialogs_tests.rs snapshot_notices — states of the spec with no snapshot
Scenario: S3-c Name too long / duplicate, root-user field warning, Key file errors (missing, `.pub`), Start folder error, IPv6 form; S10 notices `secret_no_copy` and "saved connections were not read; Add is off"; S5 store-refused Details (dev already names this one). Not in `every_note()` / any case.
Fix: add cases (each at 80x24 en + vi) in the next snapshot batch, or state in the notes they are covered by assertion tests elsewhere.

[minor] ssh_form_tests.rs:snapshot_secret_mask_is_length_blind, ssh_dialogs_tests.rs:snapshot_ask_once — cursor not compared
Scenario: SEC-S2-8 also says the cursor stays still after the mask; `Backend::to_string` has no cursor, so a 3-char and a 40-char secret could place the cursor differently and the test passes.
Fix: also assert equal `t.get_cursor_position()` of the two terminals.

[minor] goldens (all) — text only
Scenario: `Backend` Display carries no style, so dim / warning / error, the focus fill and the dimmed [Accept] during the guard (S4) are unproven; `snapshot_host_key` only asserts the fingerprint text during the guard.
Fix: accept as a project-wide limit, or add one style assertion for [Accept] dim during the guard.

[minor] `s3f_discard_*_80x24` — the Discard box is centred on the form and leaves form fragments at its sides (`Người dùn│`, `│hóa`)
Scenario: stacked modal, no cut text of its own; looks untidy. Spec S3-f draws the box alone.
Fix: polish in product code (clear a margin), or accept.

SEC-S2-8 check: both tests compare the whole drawn screen of a 3-char (`cn3`) and a 40-char secret (`assert_eq!(cells[0], cells[1])`), assert exactly 8 `•` and that the typed text is absent; Password and Passphrase, en and vi, plus S9. Real. SEC-S2-27/USER-21: grep of all 148 goldens finds only `host.example`, `host1/2.example`, `db.host.example`, user `deploy`, `/home/user/.ssh/id_example` (spec value); no canary string in any golden.

## Files read
ssh_form_tests.rs, ssh_dialogs_tests.rs (diff), UI spec S3-S10 (l.373-760), notes 04_dev_S2-21.md, about 40 goldens, grep over all goldens.

## Rule check S2-21
| Rule | Result | Evidence |
|---|---|---|
| AC-2 | pass | S3-a..f goldens en+vi; default/password/key variants, edit, validation, test result lines |
| AC-4 | pass | s4_host_key en/vi at 80, 160, 50 (fingerprint wrapped, not cut) |
| AC-5 | pass | s5_changed (port 22 / other port, with/without ssh said) and 19 Details classes en+vi |
| AC-11 | pass | s7 listed / kept "not connected in this window" / connected / shared, s8 x2 |
| SEC-S2-8 | pass | assert_eq on full-screen text of 3-char vs 40-char (cursor not compared: minor) |
| SEC-S2-27 | pass | grep: example hosts, user deploy, no canary text in goldens |
| GOLDEN | pass | goldens written once, plain run green per notes; one golden (s8 programs) records a spec deviation (minor above) |
| REAL | pass | layout matches spec drawings; minor indent deviations listed |
| EASE | pass | buttons and key hint visible at 80x24 in all forms/dialogs, vi included |
| USER-13 | pass | no code decisions moved to the model; snapshots only |
| USER-21 | pass | grep above |
| BASE-3 | pass | no product code in diff |

APPROVED

## Re-check quick pass 1
Scope: `git diff fbe1a85f d56e63b2` (cut_name, dialog.rs wrap/wrap_fill, ssh_form.rs, tests, 40 goldens). No suites run. Goldens read: s8_disconnect_programs en, s5_changed en, s3f_discard en, s3c_key_public en, s3d_ok_root en.

Finding 1 (S8 cut with marker): fixed. Golden shows `>_ a-very-l… (1), >_ a-very-l… (2), >_ a-very-l… (3), …`; cut marker and `(n)` kept, `>_` stays with its name, names distinct. `cut_name` is used only at ssh_dialogs.rs:666 and feeds the dialog message only: no clipboard, name matching or file write (dialog.rs has no clipboard path except the secret input refusal). NBSP is drawing only.
Finding 2 (spec indents): fixed, build changed to the spec. S5 golden: `ssh said: @@@…` fills the label line, the command is indented 2 cells; S3-d root warning indented 2 cells. Matches spec l.565.
Finding 3 (missing snapshots): fixed. 7 validation cases, `secret_no_copy` and store-not-read notices, 8 store-refused Details classes, en + vi.
Finding 4 (cursor): fixed. `get_cursor_position()` of the 3- and 40-char terminals is asserted equal in the form mask test and in S9.
Finding 6 (Discard alone): fixed. ui/ssh_form.rs draws only the Discard box while `form.discard` is open; the golden has no form fragments. Input is already captured while discard is open (commands/ssh_form.rs:580, 595, 611), so not drawing the form dialog does not leave stale hit rects in use.
Finding 5: not in scope (report only, per D-SSH2-62).

`wrap` is shared (SWEEP-4). Callers: ui/cleanup_view.rs:571, ui/find_bar.rs:63 and :295, ui/palette.rs:45, :62, :351, ui/dialog.rs:895-951 (via wrap_text), :1501, :1529. The change keeps leading spaces of a paragraph (capped at width/2); before, they were dropped. `wrap_fill` is called only for the dialog `note` (dialog.rs:907). Only SSH text has intentional leading spaces: the i18n strings that start with a space are `tab_starting` (not wrapped here), vi `label_*` (tab/label chrome) and vi `confirm_tabs/confirm_skipped/confirm_limit` (vi.toml:279-281). Those three are cleanup/replace confirm texts and now show a 1-cell indent where a leading space was dropped before; no non-SSH golden is in the diff, and the dev's ui:: dialog/palette/explorer set was green, so no golden covers them.

## Findings
[minor] vi.toml:279-281 (`confirm_tabs`, `confirm_skipped`, `confirm_limit`) — values begin with one space, which `wrap` now keeps as a 1-cell indent
Scenario: if these are drawn as a dialog message/paragraph through `wrap`, the vi text gets a 1-cell indent the en text lacks. No golden covers them, so the change would not be caught.
Fix: drop the leading space in those three strings (the en strings have none) or confirm they are joined to a previous text and never start a paragraph.
[minor] ssh_form_tests.rs (`s3c_key_public`, `.replace(&fx.dir.path()..., "/home/user/.ssh")`) — substitution is sound for privacy (golden has no real path, USER-21 ok) but length-dependent
Scenario: the replacement happens after rendering, and the golden is aligned only because the temp dir name is 15 cells (`/tmp/.tmpXXXXXX`). A different TMPDIR (longer or shorter) changes the wrap and column alignment, so the test fails there (loud, not silent).
Fix: use a fixed-length fake: create the key file under a temp dir, or pad/trim the replacement to the real path's length, or assert on the line text instead of the whole screen.

## Rule check S2-21 (quick pass 1)
| Rule | Result | Evidence |
|---|---|---|
| AC-2 | pass | S3-c cases added en+vi; root indent now matches spec |
| AC-5 | pass | s5_changed indents and `ssh said:` as spec l.565; 8 store-refused Details en+vi |
| AC-11 | pass | s8 programs: `(n)` kept, `>_` with name; NBSP drawing only |
| SEC-S2-8 | pass | cursor position of 3 vs 40 chars asserted equal (form + S9) |
| SEC-S2-27 | pass | key_public golden uses a fixed fake path; no real temp path |
| USER-21 | pass | goldens use host.example / deploy / /home/user/.ssh only |
| GOLDEN | pass | non-SSH goldens untouched; temp-path substitution length-dependent (minor) |
| EASE | pass | Discard box alone, buttons visible; names distinguishable |
| BASE-3 | pass | changes are the ones named in D-SSH2-62; `wrap` change is small and capped |

APPROVED
