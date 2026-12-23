# FIX5-ROW a dropped SSH place leaves its root folder as a row of its own

Status: DONE. Worktree `.worktrees/fix5-int`, base 1905e7d8.

## Root cause
- `commands/explorer.rs` `push_ssh_rows`: `section(p).filter(|s| s.live)` kept a down place out of `owned`, so the "places no connection owns" loop drew its root folders (depth 0) under the connection's status line. They were rows of a dead section, so a click did nothing.
- Second gap: `explorer_ssh::lists_tree` also listed the tree while `Busy(Reconnecting)`.
- Found while testing the cursor: a connection row changes form (own row vs tree root), so `rebuild` lost it and jumped to the first local folder.

## Files changed
- `crates/vr-ide/src/commands/explorer.rs`: a connection always owns its place (tree only while the link is up); `rebuild` follows the connection row by id, and a cursor on a folder of a place that went down moves to its connection row (`connection_row`, `row_of_down_place`).
- `crates/vr-ide/src/commands/explorer_ssh.rs`: `lists_tree` is `Connected` only.
- `crates/vr-ide/src/explorer_tests.rs`: 5 new tests; the disconnected-row test now expects no folder rows (D-FIX5-5); the s1e test forbids server rows in both states.
- `crates/vr-ide/src/remote_lifecycle_tests.rs`: `a_dropped_link_leaves_only_the_connection_row` (real link kill, question open, give-up).
- `snapshots/…ssh_s1e_reconnecting_{en,vi}_{80x24,160x48}.snap`: tree rows gone, arrow `▸`.

## Behaviour and limit
- A down place with a saved connection shows only the connection row and its status line.
- A down place with no connection in the view (saved connection refused by the store, or no SSH section) keeps its root rows, as before: it has no other row, and dropping them would leave no trace. In current non-test code every new place comes from a saved connection (`ssh_conn/registry.rs` `add_ssh`), so this is an edge; those rows carry no state marker. A marker would need a new row kind and text: not done.
- Not replayed on a real server (BASE-37): the real-link test above stands in for it.

## Failure cases
- two folders in one place: test explorer_tests.rs::a_down_connection_shows_only_its_row
- two places, one down and one up: test explorer_tests.rs::a_down_connection_hides_its_folders_and_no_other_places
- down place without a saved connection: test explorer_tests.rs::a_down_place_without_a_saved_connection_keeps_its_root_rows
- selection and cursor on a folder of the place at the drop: test explorer_tests.rs::the_cursor_on_a_dropped_folder_moves_to_its_connection_row
- keyboard and pointer past the last drawn row: same test
- file tab of the place stays open: same test
- local folder unaffected: a_down_connection_hides_its_folders_and_no_other_places
- tree and expanded folders back after reconnect: a_down_connection_shows_only_its_row
- reconnecting state: a_reconnecting_connection_lists_no_tree

## Tests added / run
- Red before the fix: 4 of the first 5 tests failed (folder rows `logs`, `other`, `w`, and the tree while reconnecting); the no-connection test passed, it pins existing behaviour. The real-link test was run with the old `explorer.rs` copied back: FAILED `while the question is open` left 1 right 0; restored with `cp`, `cmp` identical.
- `cargo test -p vr-ide --lib --locked -- explorer ssh_snapshots remote_lifecycle pointer`: ok. 325 passed; 0 failed
- `… --lib -- ssh_conn session place_tests ui::tests terminal_full remote_connect remote_explorer`: ok. 609 passed; 0 failed; 6 ignored
- `cargo test -p vr-ide --locked --test remote_guard`: ok. 36 passed; 0 failed; 1 ignored
- `cargo test -p vr-ide --locked --test ssh_sources`: ok. 15 passed
- guard: `cargo fmt --all --check` -> FMT-OK; `cargo clippy --workspace --all-targets -- -D warnings` -> exit 0 (`Finished dev profile`)
- `rule-checks.sh related-tests FIX5-ROW` names tests/{ssh_e2e,…}, vr-remote e2e and tests/deb/run.sh by word match; those need a real sshd or a package build and were not run.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| "section owned by a connection" rule | `push_ssh_rows` | extended in place |
| find a connection's row | `reveal_section`, `show_section` | new `connection_row` (two one-line helpers in `Explorer`) |

## Self-review
- correctness: ok, traced drop -> question -> give-up with the real link
- edge cases: ok; the no-connection edge is under "Behaviour and limit"
- contracts: ok, none changed
- error handling: ok, no new fallible path
- tests: ok
- maintainability: ok
- performance: ok, lookups are over rows and connections once per rebuild
- security: ok, no new input or I/O

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: explorer.rs, explorer_ssh.rs, their tests and 4 snapshots |
| BASE-2 | pass | no signature of a public item changed |
| BASE-3 | pass | red runs under "Tests added / run" |
| BASE-4 | pass | outputs under "Tests added / run" |
| BASE-5 | pass | every cargo test and clippy went through run-heavy.sh |
| BASE-6 | pass | new comments are 1 line each in explorer.rs |
| BASE-11 | pass | no git write command; mutation undone with cp |
| BASE-19 | pass | this file, written from the start |
| BASE-25 | pass | guard lines under "Tests added / run" |
| BASE-32 | pass | D-FIX5-4 (no reconnect added), D-FIX5-5 (explorer_tests.rs), D-FIX5-12 not built |
| BASE-37 | pass | real-link test remote_lifecycle_tests.rs; no real server available, stated above |
| BASE-38 | pass | rustfmt on the 4 changed .rs files only |
| BASE-46 | pass | evidence on the final code; source copies removed from qa-artifacts |
| BASE-51 | pass | `cmp` identical after the mutation and after a debug line in explorer_tests.rs |
| BASE-56 | pass | two small helpers, both called from rebuild |
| COST-1 | pass | run-heavy.sh |
| COST-3 | pass | no sleep or poll loop |
| COST-5 | pass | no background task of this agent is running |
| COST-8 | pass | Edit, plus perl substitutions on test code |
| COST-10 | pass | related-tests output under "Tests added / run" |
| COST-15 | pass | s1e snapshots updated once, after the code |
| COST-26 | pass | no full suite; filtered runs only |
| COST-31 | pass | "Failure cases" and "Self-review" |
| USER-21 "tests, texts and notes never name the user's other projects, hosts or accounts; use example.com" | pass | new tests use example.com, devbox, build-01 |
| USER-28 "run the check after the last edit; rerun only the failed and related set" | pass | related, guard and clippy ran after the last edit |

n-a: BASE-7 (no commit) · BASE-8, BASE-17 (no dependency or toolchain) · BASE-9, BASE-21, BASE-41, BASE-43 (no input, secret or access change) · BASE-12, BASE-40 (nothing outward) · BASE-13, BASE-31 (no deletion of user files, no container) · BASE-14, BASE-15 (nothing stopped; one run awaited by notification) · BASE-16 (Reuse table above) · BASE-18 (no sub-agent) · BASE-20 (nothing removed) · BASE-22 (no new external name) · BASE-23 (one entry path: the rows built by rebuild) · BASE-24 (no index change) · BASE-26, BASE-28, BASE-39 (no rewrite, third party or schema) · BASE-27, BASE-30, BASE-42 (no shared data or timing setting) · BASE-29, BASE-49 (no browser or external tool probe) · BASE-33, BASE-48 (no outside system state) · BASE-34 (no step blocked) · BASE-35, BASE-36, BASE-45, BASE-52 (leader's records) · BASE-44 (no fake adapter change) · BASE-47 (no computed value changed) · BASE-50 (developer, not verifier) · BASE-53 (no stored value) · BASE-54 (worktree target as the brief says) · BASE-55 (native TUI tests are the suite) · COST-2, COST-6, COST-7, COST-11, COST-13, COST-19, COST-20 (no UI browser, e2e or audit) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader's rules) · COST-16, COST-17, COST-18 (small logs; no golden merge or full run) · COST-21, COST-24, COST-30 (verifier rules) · COST-23, COST-25, COST-28 (no long run, load or flake) · COST-37, COST-38, COST-39 (shared build as set; per-task mode; no leaked process named by run-heavy)

## Quick pass 1
Base 925923c6 (team/fix5-sc merged in).
- Finding 1 (cursor): fixed. `row_of_down_place` now moves to the connection row when the section is not live or the state does not list the tree. New test `the_cursor_moves_to_the_connection_row_when_only_the_view_knows_of_the_drop`: red first (left 1, right 5), green after.
- Finding 2 (decision ID in the test banner): fixed.
- After the last edit: `cargo test -p vr-ide --lib --locked -- explorer ssh_snapshots remote_lifecycle pointer` -> ok. 326 passed; 0 failed. `cargo fmt --all --check` -> FMT-OK. `cargo clippy --workspace --all-targets -- -D warnings` -> exit 0. remote_guard not run (final gate, as asked).
- Self-review: ok; two files, no new state.
