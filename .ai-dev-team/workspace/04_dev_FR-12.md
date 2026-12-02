# FR-12 accent-free multi-word palette needles
- Files changed: crates/vr-fs/src/file_index.rs (worktree .claude/worktrees/fr12).
- Root cause: nucleo's normalize table lacks the stacked-mark Vietnamese letters (ế ộ ử ..., U+1EA0..1EF9), so the haystack kept "ế" while the plain needle had "e". Whitespace stripping was not the cause.
- Fix: `vietnamese_base`, called first in `fold`.
- Test: file_index_query_matches_vietnamese_double_diacritics_and_multi_word_needles. Red: "vao che do sua" -> []. Green after fix.
- Reuse: extended the existing `fold` (FR-11); nothing new to index.
- Commands (trimmed):
  - `cargo test -p vr-fs` -> 75 passed, 0 failed, 1 ignored (also via run-heavy.sh)
  - `run-heavy.sh cargo test -p vr-ide --lib palette` -> 39 passed
  - `cargo fmt --all --check` -> clean
  - `cargo clippy --workspace --all-targets -- -D warnings` -> Finished, no warnings (first run flagged `cp % 2 == 0`, fixed with is_multiple_of)
- Nothing left running.
- Out-of-scope: none noticed. Deviation: the throwaway edit script was first written to /tmp/p.pl; copied to $TEAM_WS/qa-artifacts/FR-12/fold-patch.pl.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff touches only crates/vr-fs/src/file_index.rs (fn `vietnamese_base`, `fold`, one test) |
| BASE-2 | pass | `FileIndex::query` signature and return shape unchanged |
| BASE-3 | pass | test above was red ("vao che do sua" -> []) before the fix, green after |
| BASE-4 | pass | trimmed output of the final runs in Commands above |
| BASE-5 | pass | vr-fs whole and vr-ide palette ran through `$TEAM_BIN/run-heavy.sh` |
| BASE-6 | pass | code, comments and notes in English |
| BASE-7 | pass | no commit or stage made by me |
| BASE-8 | pass | no dependency added; table written in-crate |
| BASE-9 | pass | pure in-memory string folding, no input boundary or I/O added |
| BASE-10 | pass | only vr-fs and `vr-ide --lib palette` ran |
| BASE-11 | pass | no stash/checkout/restore/reset |
| BASE-14 | pass | all commands ran in the foreground, no sleep/polling |
| BASE-15 | pass | started no background process |
| BASE-16 | pass | Reuse line above: extended `fold` |
| BASE-18 | pass | no sub-agents started |
| BASE-19 | pass | this file created first and updated per step |
| BASE-24 | pass | no git add/commit/index change |
| BASE-25 | pass | `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` ran last on final code, clean |
| BASE-38 | pass | `cargo fmt -p vr-fs` ran only on the changed crate |
n-a: BASE-12, BASE-13, BASE-17, BASE-20, BASE-21, BASE-22, BASE-23, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50 (no other repo, untracked/shared env, toolchain, removal, secrets, new names, extra entry path, rewrite, DB, third-party code, browser, containers, schema, outward write, credentials, runner settings, fakes, AC/decision/user-rule lists or verifier role in this one-function bug fix) · BASE-37 (defect reproduced in the real vi titles at the ranking layer by a unit test; no live TUI replay was run) · BASE-51 (no mutation or probe edit of a project file)

| Rule | Status | Evidence |
|---|---|---|
| COST-1 | pass | heavy runs via run-heavy.sh |
| COST-2 | pass | ran only my own tests |
| COST-3 | pass | no sleep loops |
| COST-4 | pass | no whole-suite run beyond vr-fs and palette |
| COST-5 | pass | no browser or server started |
| COST-8 | pass | edits batched in few turns |
| COST-9 | pass | nothing left running |
| COST-10 | pass | `grep` for FileIndex users found palette.rs; its tests ran |
| COST-13 | pass | script copied to $TEAM_WS/qa-artifacts/FR-12/fold-patch.pl (first written to /tmp, see deviation) |
| COST-16 | pass | output filtered with grep/tail |
n-a: COST-6, COST-11, COST-12, COST-14, COST-15, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22 (no audit, e2e, CI wait, golden, image, sweep, qc or leader duty in this task) · COST-7 (no data lookup needed)

## Quick pass
Tests only, crates/vr-fs/src/file_index.rs (worktree fr12q). No product code change.
- New test `file_index_query_folds_stacked_marks_on_i_y_and_capitals`: ky/kỳ, i/ỉ, an/Ấn, o/Ổ.
- che-do assertion now compares the top two hits as a sorted set.
- Mutation proof (copy in qa-artifacts/FR-12/, restored with cp, cmp clean): disabling the i arm fails on "i", y arm on "ky", o arm on "o", a arm on "an", forcing every fold to capital fails on "kỳ". Forcing every fold to lowercase still passes: matching is case-insensitive for lowercase needles and the needle folds the same way, so no case can distinguish it.
- `cargo test -p vr-fs`: pass. Guard (fmt --check + clippy -D warnings): pass.

| ID | Result |
|---|---|
| BASE-3 | pass |
| BASE-24 | pass |
| BASE-25 | pass |
| BASE-51 | pass |
| COST-9 | pass |
