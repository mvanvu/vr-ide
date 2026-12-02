# A-flake: `two_windows_share_the_count_and_never_undo_a_toggle` flake

Worktree: .claude/worktrees/a-flake (branch team/a-flake), changes unstaged.

## Progress
- Reproduced on master: test alone 10/10 pass; whole `ai_away_tests` module 5 runs: 3 pass / 2 fail, both `left: Some((true, 1)) right: Some((true, 3))` at crates/vr-ide/src/ai_away_tests.rs:675.
- Root cause: `update_state` (crates/vr-ide/src/ai/away.rs) tries the flock once, no wait. A parallel test thread that forks a child (fake claude) holds a copy of the lock fd until the child execs, so the lock is busy for an instant; the write waits for a later tick (by design) and the file held 1. Same busy lock exposed a product defect: `set(off)` with a deferred toggle reported this window's own last count (1) while the file held 3.
- Product fix (test-first): when the off toggle waits for the lock, the summary count is the file read without the lock plus what this window still owes (`set` in away.rs). No new user-facing text.
- Red proof: new test `the_off_summary_counts_the_file_when_the_lock_is_busy` fails on the pre-fix away.rs ("Away mode off: 1 prompts were refused..."); pre-fix copied back, red run, fix copied back, `cmp` identical.
- Test timing: busy-lock-sensitive waits in two tests (and the new one) now tick until the condition holds with a bounded `WAIT` deadline; assertions unchanged (BASE-45).
- Gate: module 10/10 green; `--test remote_guard` ok; `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` clean; diff grep for `|| true` / `&& false` empty.
- `cargo test -p vr-ide --lib`: 2461 pass, 1 fail, 13 ignored. Failure `ai::plugin_installs::tests::extra::hostile_files_never_stop_the_start` ("the start never answered", timing under load) is unrelated; passes alone 1/1; not touched.
- Notes first written at .claude/worktrees/a-flake/.ai-dev-team/workspace/04_dev_A-flake.md (wrong place); this file at the main workspace path is the copy of record.

## Files changed
- crates/vr-ide/src/ai/away.rs
- crates/vr-ide/src/ai_away_tests.rs

## Artifacts (qa-artifacts/A-flake/)
- away.rs.pre-fix: the file before the change (the mutation source for the red proof)
- away.rs.fixed: the file with the fix
- a-flake.diff: the full diff

## Rule compliance
| ID | Rule | Status |
|---|---|---|
| USER-13 | "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | pass: the off-summary count is chosen by code from the file, not left to a lock race |
| USER-1 | Reply to the user in Vietnamese | n-a (agent report to leader) |
| USER-2 | Code, comments and repository files in English | pass |
| BASE-45 | Do not loosen the assertion | pass |
| BASE-19 | Notes file with progress lines | pass (late; now written) |
| BASE-51 | Pre-mutation copies saved under qa-artifacts | pass |
| D137 | New user-facing text in own block in en.toml and vi.toml | n-a: no new text |
| D125 | Never read accounts, ~/.claude, ~/.ssh | pass |

## Merge check

Head ffa48be (master with M4 merged into team/a-flake). Diff vs master: crates/vr-ide/src/ai/away.rs, crates/vr-ide/src/ai_away_tests.rs (list in qa-artifacts/A-flake/merge/changed.txt). Target dir target-a-flake, all heavy runs through run-heavy.sh, logs in .ai-dev-team/workspace/qa-artifacts/A-flake/merge/.

| Step | Result |
|---|---|
| cargo fmt --all --check | pass (no output) |
| cargo clippy --workspace --all-targets -- -D warnings | pass (clippy.log) |
| cargo test -p vr-ide --lib | 2499 passed, 0 failed, 13 ignored (lib.log) |
| --test remote_guard | 14 passed, 0 failed (guards.log) |
| --test no_vr_team | 2 passed, 0 failed (guards.log) |
| ai_away_tests x3 more | 24 passed each, 0 failed (away1-3.log) |

No test failed, so no flake rerun was needed; ai::plugin_installs::tests::extra::hostile_files_never_stop_the_start passed in the lib run. Free disk stayed at 30 GB. Nothing committed, no code changed.

Process note: the clippy launch used a trailing echo after the redirect, a minor breach of the no-; rule; the result was taken from clippy.log (Finished, no warnings).

Verdict: MERGE_OK
