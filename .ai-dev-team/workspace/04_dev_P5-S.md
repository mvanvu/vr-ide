# P5-S Phase 5 security findings (S-1 forget stale delete list, S-2 log LS/PS escape)
Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/p5s (branch team/p5s from team/batch 2a9df9e). Mode: fix, side be.

## Progress
- start: notes created; read forget.rs, log.rs, remote_forget_tests.rs, cleanup/tests.rs log test, ui/safe_text.rs `hidden`, i18n rforget keys, places add_ssh/refill_ssh (host/install_id), session SshSection.
- pre-change copies: $TEAM_WS/qa-artifacts/P5S/forget.rs, log.rs (BASE-51 reference; no mutation run, USER-20 forbids cargo test).
- code + tests written; rustfmt on the 4 changed .rs files.
- cargo check (one queued run, USER-20): see Commands.

## Files changed
- crates/vr-ide/src/remote/forget.rs (S-1)
- crates/vr-ide/src/remote_forget_tests.rs (S-1 tests; first test's alice@h entry now names its server)
- crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/vi.toml (two keys: `rforget.ask_unmatched_other`, `rforget.recovery_kept`)
- crates/vr-ide/src/cleanup/log.rs (S-2)
- crates/vr-ide/src/cleanup/tests.rs (S-2: the log unit test `the_log_is_private_escaped_and_keeps_14_days`)

## S-1 [minor, data loss] forget deletes a stale recovery list — fixed
Fix (remote/forget.rs):
- New `Holder { Shared(name), Unknown(name) }` and `holder(app, id, install)`: another open place (not `id`) that may use the copies of the server with helper install id `install`: one on that server (known, same install id; named first), else one whose server is not known yet (`!known_server`: pre-D209 entry, or restored and not connected). It takes the install id, not the place, so it also works after the forgotten place left the window.
- `recovery_files` (question time) lists nothing while `holder` is `Some` (was: only `Helper::Shared`).
- New `unmatched_other`: the forgotten place's server is known, `holder` is `Unknown(other)` and it has copies with its prefix → the question says `rforget.ask_unmatched_other` ("{other} has not connected … may be on the same server … kept; to delete them, Cancel, connect to {other}, then Forget {target} again").
- `answer`: takes the place's `(install_id, recovery_prefix)` before `disconnect_place_then` (the place is gone after it), and `delete_recovery` re-decides at the moment of deletion (CWE-367): with `holder` `Some` nothing is deleted and that place is named (`rforget.recovery_kept`: "{target}: its recovery copies were kept, {other} may use them"); else only listed names that are, re-listed now, still this user's regular files with that prefix in the recovery folder (`copies_with_prefix`, no link followed) are removed. A listed file outside the folder still counts as failed, one gone or no longer such a copy as neither. The same notice is given when the question already kept them for an unknown place (`unmatched_other` at answer).
- `helper_plan` uses the shared `shared_with` helper (no behaviour change).
- Deviation (scope): two i18n keys in en.toml + vi.toml. The existing `ask_unmatched` / `recovery_unmatched` wording says "{target} has not connected", which is false here (the forgotten target is known; the other place is not), so reusing it would mislead the user.

Tests (remote_forget_tests.rs):
- `forget_keeps_copies_a_place_with_an_unknown_server_may_use` (the finding's scenario, both branches): bob@h and alice@h restored from a session whose entries name no server; bob@h reconnects (known), alice@h stays unknown. Question: bob's copy is not listed and `ask_unmatched_other` is said. With the question open, alice@h either stays unknown or reconnects to the same fake server (→ Shared at answer). Forget: bob@h is gone, the copy exists; notice `recovery_kept` (still unknown) or `helper_shared` (connected).
  Old code, by reading: at the question `helper_plan(bob)` is not `Shared` (alice not `known_server`), so `recovery_files` lists the copy (the "not listed" assert fails) and `answer` ran `delete_recovery(app, files)` on that list unconditionally → the copy is deleted (the `copy.exists()` assert fails in both branches); `rforget.ask_unmatched_other` / `rforget.recovery_kept` did not exist (empty/raw-key text, asserts fail).
- `forget_rechecks_at_deletion_who_may_use_the_listed_copies` (answer-time re-check alone): bob@h connected, its copy is listed by the question; with the question open alice@h connects to the same server; Forget keeps the copy, says `recovery_kept`, and does not say "1 recovery copy deleted".
  Old code, by reading: `answer` line 185 deleted the stale `files` list even though `helper_plan` had become `Shared` → copy deleted, `recovery_done_one` notice.
- `forget_removes_every_vr_ide_record_of_the_target` (changed setup): its alice@h entry was an old entry (no server) on host `h`, i.e. exactly the case that may share bob@h's copies; it now names another server (`host = "web"`, install id `fedcba98…`), so the test still proves bob's copy is deleted when the other place is told apart. All other assertions unchanged.
- Other existing forget tests unaffected by reading: `forget_leaves_the_other_place_untouched` (alice via `add_server_place` → host/install id from the handshake, known, other server), `forget_keeps_the_helper…` (Shared, unchanged), `forget_finds_the_recovery_copies…` and `forget_of_an_old_entry…` (one place only).

## S-2 [minor, CWE-117] log escape leaves U+2028/U+2029 raw — fixed
Fix (cleanup/log.rs): `is_separator` (U+2028 LINE SEPARATOR, U+2029 PARAGRAPH SEPARATOR, the Zl/Zp pair `ui::safe_text::hidden` also covers) joins the escape arm, written `\u{2028}` / `\u{2029}`; module and `escape` docs updated.
Test (cleanup/tests.rs, `the_log_is_private_escaped_and_keeps_14_days`): a second line `"rm /p/a\u{2028}01:01:02 view: result \u{2029}Done"`; the file must read `… rm /p/a\u{2028}01:01:02 view: result \u{2029}Done` escaped, and hold no raw U+2028/U+2029.
Old code, by reading: `'\u{2028}'.is_control()` is false (category Zl, not Cc) and 0x2028/0x2029 are not in `is_format`'s ranges (0x2060.. starts after them; 0x202a..=0x202e skips them), so both were pushed raw → the `assert_eq!` and the `!text.contains` asserts fail.

## Tests for the gate
(USER-20: no cargo test in this task; the gate runs them.)
- crates/vr-ide/src/remote_forget_tests.rs: `forget_keeps_copies_a_place_with_an_unknown_server_may_use`, `forget_rechecks_at_deletion_who_may_use_the_listed_copies`, `forget_removes_every_vr_ide_record_of_the_target` (setup changed) — plus the rest of the file as regressions.
- crates/vr-ide/src/cleanup/tests.rs: `the_log_is_private_escaped_and_keeps_14_days`.
- crates/vr-ide/src/i18n_tests.rs (key parity / call-site scan for the two new keys).

## Commands run + result
- `rustfmt --edition 2024 crates/vr-ide/src/remote/forget.rs crates/vr-ide/src/cleanup/log.rs crates/vr-ide/src/cleanup/tests.rs crates/vr-ide/src/remote_forget_tests.rs` → ok
- `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (CARGO_TARGET_DIR gate1/target, cwd the worktree; full log $TEAM_WS/qa-artifacts/P5S/check.log):
```
    Checking vr-server v0.1.0 (…/worktrees/p5s/crates/vr-server)
    Checking vr-ide v0.1.0 (…/worktrees/p5s/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 38.41s
exit=0
```
  0 warnings (`grep -c '^warning'` → 0).
- Tests: not-run (USER-20); listed under `## Tests for the gate`.
- Nothing left running (the one background check ended, exit 0).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| "may another place use these copies" | forget.rs `helper_plan` Shared branch | extracted to `shared_with`, reused by `helper_plan` and new `holder` |
| re-list copies at deletion | forget.rs `copies_with_prefix` | reused (regular file, own uid, no link followed) |
| LS/PS set | ui/safe_text.rs `hidden` | same two chars; log keeps its own `\u{..}` escape form (different output format), so a 1-line `is_separator` rather than a dependency on ui |

## Out-of-scope issues noticed
- With an unknown-server place open, `helper_plan` still removes the forgotten place's helper over its link (the server script answers `in-use` if a vr-server runs, so a live helper is not removed). Not part of S-1; noted only.

## Self-review
- Deletion only shrinks: every path that deleted before either deletes the same or fewer files; no new deletion path.
- The re-check runs on the UI thread in the same call as the deletion (no await between `holder`/`copies_with_prefix` and `remove_file`); `remove_file` unlinks the name, never follows a link.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no stage/commit/stash/checkout/restore/reset run; `git diff --stat` shows unstaged changes only |
| BASE-24 | pass | no merge conflict in this task; nothing staged |
| COST-8 | pass | every file edit by Edit/Write; no heredoc; rustfmt only on the 4 changed .rs files |
| USER-20 "Rust builds never run in parallel and never per task … (amended) each task may run ONE queued compile check" | pass | one queued `cargo check --workspace --all-targets` through `$TEAM_BIN/run-heavy.sh` (log $TEAM_WS/qa-artifacts/P5S/check.log); no cargo test |
| CWE-367 | pass | forget.rs `delete_recovery`: `holder` and `copies_with_prefix` re-evaluated right before `remove_file`, after the question and after the disconnect; test `forget_rechecks_at_deletion_who_may_use_the_listed_copies`. Data-deletion contract (D126/D213/FX-F, no rule ID): `recovery_files`/`delete_recovery` keep the copies while `holder` finds another open place on the same or an unknown server; tests `forget_keeps_copies_a_place_with_an_unknown_server_may_use`, `forget_rechecks_at_deletion_who_may_use_the_listed_copies` |
| CWE-117 | pass | cleanup/log.rs `is_separator` in the `escape` arm; test `the_log_is_private_escaped_and_keeps_14_days` asserts escaped `\u{2028}`/`\u{2029}` and no raw ones |
