## Review S2-26c

Diff 770bbc27..87b392b4 read in full (17 files). No suites run.

Findings
- [minor] crates/vr-ide/src/completion_tests.rs:35-37 — still holds the inline `Builder::new().prefix("vrT4").tempdir_in("/tmp")` pattern, a second copy of the temp-root code (BASE-16). Dev notes already flag it as out of list. Fix: `crate::tmp_tests::short_dir("vrT4")` in a follow-up (same fixed-length random suffix, so drawn paths stay stable).
- [minor] crates/vr-ide/src/ssh_conn/actions_tests.rs:113 — `Builder::new().prefix("a-").tempdir()` still follows TMPDIR. Not an `/tmp` duplicate and not in the red list; consider short_dir("a-") if it turns red at a long TMPDIR.

Checks
- One helper: `tmp_tests::short_dir` is the only new code; every edited site calls it. No other `tempdir_in("/tmp")` left except completion_tests.rs:37 (above).
- BASE-3: every edited line changes only the temp-folder constructor. Removed `set_permissions` in askpass_tests `private_dir` is now done in the helper (0700); `PermissionsExt` is still used elsewhere in that file (no unused import). No assertion, expected path or text changed. `<tmp>` redactions in remote_file_tests.rs:374/1483 derive from the fixture's own path and are untouched. Prefix `.tmp` equals tempfile's default, so names are unchanged where plain `tempdir()` was used.
- short_dir safety: tempfile Builder gives a random unique name per call (no shared folder, parallel tests cannot collide); mode 0700 set after creation; `TempDir` removes the folder on drop, so no leak under /tmp except on a killed process (same as before). Tests that set their own mode afterwards (newest_tests 0755) still work.
- cfg(test) only: `#[cfg(test)] mod tmp_tests;` in lib.rs:129; helper is `pub(crate)` inside that module, absent from release.
- USER-21: no other project, host or account named in the new file or diff.

## Rule check S2-26c
| Rule | Result | Evidence |
|---|---|---|
| BASE-16 | pass (minor note) | single helper; completion_tests.rs:37 left, noted by dev |
| BASE-3 | pass | only constructor lines moved; no assertion/path/text edits |
| short_dir safety | pass | random unique name, 0700, TempDir drop cleanup |
| cfg(test) only | pass | lib.rs:129 |
| USER-21 | pass | no foreign names |

APPROVED
