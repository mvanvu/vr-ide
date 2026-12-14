# Review S2-20 (snapshots + fit; diff b5b4e416..9b5eb461)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback. Read-only for code.

## Findings
[major] crates/vr-ide/src/i18n/ssh/vi_explorer.toml:60 (+ en_explorer.toml `server not supported`) — status-line short forms cut at 80x24 (REAL/EASE, §F "short form fits")
Scenario: goldens `ssh_s1i_not_supported_en_80x24` (`server not suppo…`), `ssh_s1i_not_supported_vi_80x24` (`máy chủ không hỗ…`, `trình trợ giúp l…` = `row_helper_failed` 18 > 17), `ssh_s1f_folder_error_vi_80x24` (`! không đọc đư…`, dev's own finding). The dev notes claim "none cut" besides the folder error; four more are cut and the s1_i width assert (`<= panel`) does not see an `…` cut. §F has no row for these `<reason>` forms, so the spec's fit guarantee was never checked for them.
Fix (product follow-up, not this task): short reason texts ≤ 17 cells at depth 0 and ≤ 14 at child indent (e.g. `not supported`, `helper failed`/`trợ giúp lỗi`, vi folder short `! lỗi đọc`); then add an `…`-free assertion for every state at 80x24 and regenerate the goldens. The user may instead accept the ellipsis cut (checklist: a "known limit" is the user's decision); the snapshot task itself is otherwise complete.

[minor] crates/vr-ide/src/explorer_tests.rs:3706 (s1_d_no_folder_open) — S1-d snapshot is the explorer panel only (`rows[..len-1]`); the editor-area welcome screen the spec shows is not captured, and the cursor on the SSH header is only asserted by `rows[2].starts_with("SSH")` (not by position of `list_selected`). Also freezes vi `Chưa mở thư mục nà` (pre-existing 20-cell text cut at 19, no ellipsis) in `ssh_s1d_*_vi_80x24`. Fix: assert `app.explorer.cursor` is the header row; note the pre-existing cut as a separate item.

[minor] snapshot `ssh_s1_busy_*_80x24` — `copying helper 40 %` renders `40 %` at 80x24; the spec lists only `starting helper…` · `starting…` as shorter forms. Reads fine, but it is a spec deviation to record (or add `40 %` to the spec).

[minor] explorer_tests.rs (ssh_snapshots) — S1-f `reading…` inside the SSH section is not snapshotted. Judgement: acceptable. The row is the pre-existing italic dim row (`remote_explorer_reading_30x6`), not SSH-specific; no state hook exists. S1-j skipped: acceptable, it is the S3-c form and S2-21 snapshots it (merged).

[minor] theme.rs:964 — new test is meaningful: it uses the real `t.ok/warning/error/dim/text` fg (the same styles `ui/explorer.rs:274-277` draw) against the explorer bg (`t.text.bg`) in both themes and both depths, and `ok` was not covered before (warning/error already were, so it partly repeats). `dim` floor 3.0 matches the existing dim token floor (theme.rs:530) though the spec a11y line says 4.5 for text; fine as the repo convention. Cursor row (`list_selected`) is out of scope since the glyph colour is dropped there.

## Checks done
- Goldens vs spec: S1-a/b (rule 2, 3 `lab  192.0.2.10` 19 cells, `customer-porta…` no host; en/vi, 80/160), S1-c, S1-d, S1-e (`retry 2/3` short / long at 160, `offline · Retry`), S1-g, S1-h menus (item order, vi `Cửa sổ dòng lệnh mới` box over `│` as allowed), S1-i (short/mid/long forms, mismatch passphrase mid form), S1-k, S2 (header, connection, collapsed `▸ ●`, Down+Enter menu): match the spec drawings. Chevron rules hold (`▾` only on connected/reconnecting rows). Every S1 state has a snapshot except f-`reading…` and j (judged above).
- Colours/highlight (`›`, dim items) are not visible in text goldens; not judged.
- USER-21: grep `/tmp|/home|rainy|mvanvu` over the 92 goldens: empty. Only identities: `deploy@host.example` (46), `admin@db.host.example` (8), `bob@devbox` (16, testkit fixture, status bar); all example values, no secrets/canaries leaked.
- Not run: suites (per brief). Notes show 368 passed.

## rule-checks.sh notes-table output (on 04_dev_S2-20.md)
```
BASE notes-table 04_dev_S2-20.md:24: row "SEC-S2-27" is not one rule ID: one row per rule ID, never one per pack or a list
BASE notes-table 04_dev_S2-20.md:25: row "GOLDEN" is not one rule ID: one row per rule ID, never one per pack or a list
BASE notes-table 04_dev_S2-20.md:26: row "REAL" is not one rule ID: one row per rule ID, never one per pack or a list
BASE notes-table 04_dev_S2-20.md:27: row "EASE" is not one rule ID: one row per rule ID, never one per pack or a list
BASE notes-table 04_dev_S2-20.md:28: USER-13 row does not repeat the rule text from user-rules.md: USER-13 "<text>"
BASE notes-table 04_dev_S2-20.md:29: USER-21 row does not repeat the rule text from user-rules.md: USER-21 "<text>"
```
Dev must fix the notes table (GOLDEN-n / REAL-n / EASE-n IDs, repeat USER-13 and USER-21 text) — notes only, no code.

## Files read
02_ui-spec-ssh2.md l.127-372, 950-990; 04_dev_S2-20.md; briefs; 40 of 92 goldens (samples per state, en+vi, both sizes); explorer_tests.rs mod ssh_snapshots l.3515-3740; theme.rs diff + l.108-135, 845-900; ui/explorer.rs l.225-300 (grep); i18n/ssh/*_explorer.toml (grep).

## Rule check S2-20
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | ssh_s1c_empty_*, s1d_none_* match spec (`+ Add connection`, vi `+ Thêm kết nối`) |
| AC-6 | pass | s1ab_mixed, s1i_*, s2_* show state rows/menus per spec; cuts filed as major below |
| AC-7 | pass | s1f_folder_error_* (en long fits; vi short cut, see finding 1) |
| AC-10 | pass | s1e_reconnecting/offline_*: `retry 2/3` at 80, long at 160 |
| AC-12 | pass | s1g_restored_*: no status, no children |
| SEC-S2-27 | pass | grep of 92 goldens: example hosts only, no /tmp, /home |
| GOLDEN-1 | pass | goldens match spec drawings; vi cut at 80x24 reported (finding 1) |
| REAL | fail | `server not suppo…`, `máy chủ không hỗ…`, `trình trợ giúp l…`, `! không đọc đư…` clipped (finding 1) |
| EASE | pass | one `shots` helper; every action reachable via menu/Enter per goldens |
| USER-13 | pass | menu highlight picked by code (s2_enter_menu: Down+Enter) |
| USER-21 | pass | no real host/user/path in goldens |
| BASE-3 | pass | theme test real styles; panel asserts on text |
| BASE-16 | pass | reuses two_places, shots helpers, insta |

CHANGES_REQUESTED

## Re-check 1 (fix diff 9b5eb461..18ff254c)

No new findings. Earlier findings:
- major (status short forms cut): fixed. en `not supported` (13), vi `không hỗ trợ` / `trợ giúp lỗi` (12), vi folder short `! lỗi đọc`; goldens s1i_not_supported_{en,vi}, s1f_folder_error_vi show the whole text. vi diacritics correct, meaning kept.
- minor (s1_d welcome cut `Chưa mở thư mục nà`): text shortened to `Chưa mở thư mục` (15); the new hint assert checks it whole. Every other renderer of `welcome.no_folder` (status bar, welcome screen) has its golden updated (welcome_no_folder_vi 80x24, 40x12; s1d vi x4; remote_file_link_prompt_vi). grep of goldens: no `Chưa mở thư mục nà`, no old `server not suppo`; the remaining `trình trợ giúp` hits are other keys (busy `đang chép trình trợ giúp`, dialogs), not `row_helper_failed`.
- minor (`40 %`): accepted by D-SSH2-65, spec rows added by the leader.
- Assertions without the golden diff (reasoned from code): s1_i compares each status row (`rows[5+2i]`, matches golden line offsets) with the `SEP`-joined forms of `status_forms`; a row cut with `…` is a strict prefix of a form and equals none, so it goes red (forms that legitimately end in `…` are compared whole). s1_f at 80 wide: `line.trim() == row_folder_error_short`, a cut differs. s1_d: `rows[0].trim() == welcome.no_folder`, a cut differs. All three would catch a cut on their own.
- Remaining (note, not a finding): s1_d still has no cursor-position assert (earlier minor, judged acceptable).
- Not run: suites (per brief).

## Rule check Re-check 1
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | s1d goldens show whole hint en/vi |
| AC-6 | pass | status rows whole at 80x24, asserted |
| AC-10 | pass | s1e unchanged; text rows fit |
| GOLDEN-1 | pass | 12 goldens changed only on the key texts; no other golden holds the old texts |
| USER-13 | pass | no code change affecting it |
| USER-21 | pass | no host/path/user added in diff |
| BASE-3 | pass | asserts compare with the i18n/status_forms output, not a copy |
| BASE-51 | pass | red proof: s1_d on the new assert; s1_f/s1_i red on the golden diff, and the assert alone is shown to fail on a cut by the code reasoning above |

APPROVED
