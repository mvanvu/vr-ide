# INT6 merge of team/clk into team/int6

- Resolved: `crates/vr-ide/src/workspace.rs` (one hunk): kept `folders_label` and `short_label` (WSL) and CLK's doc on `label` ("full name"). Nothing became unused; nothing removed.
- Semantic check: title and first row come from `clock::line` only; `Workspace::label` is read by `short_label` and tests. `App::tick` marks a redraw for the clock only when `layout.tabs.height > 0` and no tab is open, so a hidden editor part (height 0) is not redrawn; the title still follows the minute (`event_loop::step`).
- Snapshots: none regenerated or accepted; the run produced no `.snap.new` / `.pending-snap`.
- `dist` symlink left as is. Target kept: `$TEAM_WS/qa-artifacts/INT6/target`. Nothing staged or committed; `git status` shows `UU` on workspace.rs until the leader adds it.

## Commands (final code; logs in qa-artifacts/INT6/)
- `cargo check --workspace --all-targets`: exit 0, no warnings (check.log)
- `env -u COLORTERM INSTA_FORCE_PASS=1 cargo test -p vr-ide --lib --no-fail-fast`: 2374 passed, 0 failed, 11 ignored (test.log)
- `cargo test -p vr-ide --test remote_guard` (guard map, merge check): 36 passed, 0 failed, 1 ignored (guard.log)
- `cargo fmt --all --check`: exit 0 (fmt.log)
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: exit 0 (clippy.log)

## Files
crates/vr-ide/src/workspace.rs

## Failure cases
none (brief)

## Self-review
- Diff of the resolution read: only the conflict markers and the replaced doc line went; no markers left in `crates/`.
- Notes were written at the end of the task, not from the start (BASE-19).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only workspace.rs edited; `## Files` |
| BASE-2 | pass | no signature changed; check.log exit 0 |
| BASE-4 | pass | `## Commands` |
| BASE-5 | pass | check, tests and clippy ran through run-heavy.sh; `cargo fmt --check` only parses |
| BASE-6 | pass | the one doc comment kept is English, 2 lines (workspace.rs, above `label`) |
| BASE-19 | fail | notes file created after the runs, without per-step progress lines; process only, no effect on the code |
| BASE-24 | pass | no git add/rm/stash/checkout run; `git status` still `UU` |
| BASE-25 | pass | guard `cargo fmt --all --check` (fmt.log) and clippy (clippy.log) exit 0 |
| BASE-46 | pass | all runs after the resolution |
| BASE-54 | pass | output only under qa-artifacts/INT6/ |
| COST-1 | pass | cargo compile and test runs through run-heavy.sh |
| COST-3 | pass | background runs awaited by notification, no sleep loop |
| COST-15 | pass | no snapshot regenerated; none pending |
| COST-16 | pass | logs in qa-artifacts/INT6/, only summaries read |
| COST-26 | pass | whole lib run once, as the brief asks for the merge check |
| COST-31 | pass | `## Failure cases`, `## Self-review` |
| AC-6 | pass | welcome_rule_tests in the 2374-pass run |
| AC-7 | pass | `a_right_terminal_takes_the_whole_column_*`, terminal_right_tests in the same run |
| AC-10 | pass | workspace_ui_tests in the same run |
| AC-11 | pass | `clock_first_row_at_three_widths`, `clock_title_has_the_line_and_no_folder`, `clock_tick_redraws_only_while_the_row_shows` in the same run |
| AC-12 | pass | COPY's tests in the same run |
| AC-13 | pass | `the_status_line_names_several_folders_by_the_first_and_a_count` in the same run |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | the resolved hunk and these notes name none |

n-a: BASE-3 (no new behaviour; merge only) · BASE-7, BASE-52 (no commit, no user request) · BASE-8, BASE-17, BASE-28 (no dependency or tool change) · BASE-9, BASE-21, BASE-23, BASE-31, BASE-39, BASE-41, BASE-43 (no input, secret, schema or access change) · BASE-10 (merged into COST-26) · BASE-11, BASE-13, BASE-30, BASE-50 (nothing moved, deleted or created on shared data; not a verifier) · BASE-12, BASE-29, BASE-33, BASE-40, BASE-49 (no outside system) · BASE-14, BASE-15 (waits were on own background runs, nothing stopped) · BASE-16, BASE-22, BASE-56 (nothing new built or named) · BASE-18 (no sub-agent) · BASE-20, BASE-26, BASE-47, BASE-53 (nothing removed, rewritten or recomputed) · BASE-27, BASE-42, BASE-44, BASE-55 (no test or flow change) · BASE-32 (no decision touched by the resolution) · BASE-34 (no step blocked) · BASE-35, BASE-36, BASE-45 (no new complaint, app or criterion) · BASE-37 (no runtime defect) · BASE-38 (no formatter rewrote a file) · BASE-48, BASE-51 (no machine state claim, no mutation)
n-a: COST-2 (merge resolver runs what the brief names) · COST-4, COST-9 (merged ids) · COST-5 (no browser or server started) · COST-6, COST-7, COST-11, COST-13, COST-19, COST-20, COST-21 (no audit, probe, e2e or QC) · COST-8, COST-10 (brief fixes the command set; one edit) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader rules) · COST-17 (no generated file conflicted) · COST-18, COST-23, COST-24, COST-25, COST-28 (no environment failure, long run, cold qc build, load or flake) · COST-30 (reviewer) · COST-37, COST-38 (build mode unchanged) · COST-39 (no process left by the runs)
n-a: USER-5 (no key change) · USER-13 (no model decision) · USER-22 (nothing removed) · USER-25 (no user docs)
