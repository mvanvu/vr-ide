# Review P5-UI (commit 9f15a9a7, base fda9864e)

Tools available: Read, Bash (non-mutating), Write (own notes), Skill, SendMessage, SubagentHandback.

## Findings
[major] crates/vr-ide/src/i18n/ssh/en_dialogs.toml:18 (+ vi_dialogs.toml:18) — hkd_notice lost its remedy hint — D-SSH2-82 (revised 19:09, user hand-off) says hkd_notice "keeps its own notice and gains a remedy hint"; the commit removed "Check DNS or ask admin (see Details)" and left only "not connected (Details in its explorer menu)", which is a pointer, not a remedy (the notice now reads like hkc_notice, and the DNS advice shows only after a click). The D-SSH2-86 reading ("tail matches the changed-key notice") conflicts with D-82 and cannot override a user decision. — Fix: keep a short hint inside the 3-row/60-col fit, e.g. en "{name}: {host}'s key does not match its SSHFP record; not connected. Check DNS (see Details)", vi "...; chưa kết nối. Kiểm tra DNS (xem Chi tiết)"; or the leader records a user-confirmed change to D-82. Re-take the s10_notices en/vi goldens.
[minor] crates/vr-ide/src/remote/lifecycle.rs (segment, `("max", &3u8)`) — a new literal 3; ssh_view.rs already has MAX_TRIES (explorer_ssh.rs:167 has the same literal, older). The count text b_offline ("3 tries") also hardcodes it. — Fix: use the one constant (BASE-16).

## Findings closed
U1 (tab names from the strip's own `term_text`, red test), U2 (offline row owns the section, tree hidden; s1e goldens show empty area), U3 (status bar shows the saved name; `(n/max)` en+vi), U4 (every Details body has a fix text, HostKeyUnknown title "host key unknown"), m5 (vi "Cây thư mục" in 4 places; no "thanh khám phá" left in i18n), m6 (mid forms "máy chủ không hỗ trợ", "trình trợ giúp lỗi"), m7 (passphrase notice en/vi), l9 (docs). l8 is NOT closed, see the major finding.

## Deviations
(a) U4 generic fix line for helper failed / server not supported: ACCEPTED. The b_helper and b_unsupported texts say what happened and what to do (EASE-4), the attempt's own detail follows, and the snapshot (80x24) shows no cut text. Inventing OS/arch/folder facts that Fail does not carry would be worse.
(b) l8: NOT accepted as it stands. Dropping the advice from the notice leaves D-SSH2-82 unmet (see major finding); keeping it in hk_dns_body helps only after the click. The fit test needs a shorter hint, not no hint.

## Rule check P5-UI
| Rule | Status | Evidence |
|---|---|---|
| REAL-7 | pass | b_* bodies say what happened and the action; passphrase notice says "checked on this machine" |
| REAL-8 | pass | offline row without tree, mid forms render in the s1e/s1i snaps (80x24, 160x48, en+vi) |
| REAL-12 | fail | l8: hkd_notice has no remedy (D-SSH2-82); the rest matches S1-a/S1-e/A10 |
| EASE-4 | pass | each Details class gives a fix; hkd notice only points to Details (see l8) |
| GOLDEN-1 | pass | snaps come from real code paths (U1 test builds real tabs); no hand-typed content seen; "ssh said: ssh: connect failed" is the test's own fake attempt detail |
| BASE-16 | partial | term_text shared with the strip (pass); the 3u8 literal in lifecycle.rs is a minor duplicate of MAX_TRIES |
| USER-21 | pass | names are web-prod, host.example, deploy@host.example |
| en/vi parity | pass | every new key (b_* x13, auth_notice_passphrase, st_reconnecting*) is in both; vi st_hk_check_failed matches the row wording |

## Files read
04_dev_P5-UI.md, decisions.md (D-SSH2-82, -86), commit 9f15a9a7 diff (ssh_dialogs.rs, explorer.rs, lifecycle.rs, i18n, docs, s10/s5/s1e/s1i snaps), explorer_ssh.rs:160-180, ssh_view.rs:170.

CHANGES_REQUESTED P5-UI

## Round 1 re-check (9f15a9a7..3581b260)
- Major (hkd_notice remedy): fixed. en "...not connected. Check DNS (see Details)", vi "...chưa kết nối. Hãy kiểm tra DNS (xem Chi tiết)" give a remedy and still point to Details, no ssh-keygen hint (matches D-SSH2-82 revised). The s10_notices en/vi goldens are re-taken (en 2 rows, vi 2 rows at 80 cols, nothing cut); the new test the_sshfp_notice_carries_a_remedy_hint asserts the hint in both languages. The fuller advice (admin, fingerprint) stays in hk_dns_body.
- Minor (MAX_TRIES): fixed. segment_for, the explorer reconnect form and b_offline ({max} in en and vi, passed as a 4th arg) all use vr_remote::supervisor::MAX_TRIES (a usize = BACKOFF.len(), already asserted = 3 in the crate's tests). No literal 3 left in these paths.
- qc low (docs/remote.md): the `!` is removed at l.73, l.88 and l.138; l.79 states the row carries the `!`. The examples (host key changed · Details, offline · Retry, keyring locked · Retry) match the s1i goldens. No new finding; the round touches nothing else.

| Rule | Status | Evidence |
|---|---|---|
| REAL-7 | pass | hkd_notice says what happened and what to check |
| REAL-8 | pass | s10 notices render in 2 rows at 80 cols, en+vi |
| REAL-12 | pass | D-SSH2-82 remedy hint restored |
| EASE-4 | pass | notice names the fix (check DNS), Details has the rest |
| GOLDEN-1 | pass | goldens re-taken from the real notice path; test reads the i18n key |
| BASE-16 | pass | one MAX_TRIES everywhere |
| USER-21 | pass | neutral names only |
| en/vi parity | pass | hkd_notice and b_offline changed in both |

APPROVED P5-UI
