# GATE-MINORS (worktree .worktrees/batch)

## Changes
- AC-1 README.md (codex section): the "session id not known" bullet now says a limit before the id is known still switches to the next account on a new conversation, nothing typed, notice ends `; new conversation, the old one stays on codex@work` (matches ai/switch.rs move_on/on_limit and the claude bullet).
- AC-2 crates/vr-ide/src/ai/run_record.rs: new `ReadError { why, final_ }` and `read_classified`; `read` keeps its signature. Final: symbolic link, not a file of this user, too long, no commit id. Transient: open_runs errors, open/fstat/read I/O errors.
- AC-2 crates/vr-ide/src/orch/runtime/monitor.rs `Ctx::prose_pin`: only final refusals (and an invalid run id) are cached in `prose`; transient errors return `NoRun::Unreadable` and are read again on the next tick. New `prose_told` keeps one notice per run id.
- Test: crates/vr-ide/src/orch/runtime/monitor_tests.rs `a_passing_run_record_error_is_read_again_and_the_prose_run_is_scanned` (runs folder mode 000 -> Unreadable status, no scan; restore 0700 -> scan report appears). Red before: the cached refusal kept the run unscanned.

## Tests for the gate
- `cargo test -p vr-ide a_passing_run_record_error_is_read_again`
- `cargo test -p vr-ide monitor_tests::a_prose_path`
- `cargo test -p vr-ide run_record` and `ai_team_tests`
Not run: no cargo allowed (D-WS2-41). `rustfmt --edition 2024 --check` on the three .rs files: ok. Changed functions re-read for types (Oid is Clone: the old code cloned the Result holding it).

## Rule compliance
Not generated: the rule-checks.sh step was not run because a hook refused the shell (see report).
