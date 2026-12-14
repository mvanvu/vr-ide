# FR-HKDHINT notes

hkd_notice (SSHFP mismatch notice) now carries a short remedy hint, en + vi.
- en: "{name}: the host key of {host} does not match its SSHFP record; not connected. Check DNS or ask admin (see Details)"
- vi: "{name}: khóa của {host} không khớp bản ghi SSHFP; chưa kết nối. Hãy kiểm tra DNS hoặc hỏi quản trị viên (xem Chi tiết)"
- Full hint stays in Details (hk_dns_body already says: check the fingerprint with the server admin, update the SSHFP record in DNS). No ssh-keygen -R suggestion.
- The notice-rows test (3 rows at 60 cols with a long name and host) forced the short form: the longer "Check its SSHFP DNS records or ask the server admin (Details in its explorer menu)" overflowed to a 4th row, so the "(Details in its explorer menu)" pointer became "(see Details)" and "the" was dropped before "admin".
- Files: crates/vr-ide/src/i18n/ssh/{en,vi}_dialogs.toml, crates/vr-ide/src/ssh_dialogs_tests.rs (expected en text), snapshots s10_notices_{en,vi}_80 (only the hkd line changed; reviewed).
- Tests: cargo test -p vr-ide ssh_dialogs 52 passed; i18n 34 passed; guard (fmt + clippy -D warnings) clean. No .snap.new left.
- Commit: not made; the guard (BASE-24) denied `git add`, so the leader stages and commits.

## Rule compliance
| Rule | Result |
|---|---|
| BASE-3 (test shows hint) | pass: exact-text assert + s10 goldens |
| GOLDEN | pass: regenerated per final text, 2 .snap reviewed, no .snap.new |
| USER-21 | pass: only placeholders (host.example, web-prod) |
| BASE/COST | pass (heavy via run-heavy, target in qa-artifacts); rest n-a |
