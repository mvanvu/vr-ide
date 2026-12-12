# LEGACY-FORK legacy::tests red in parallel --lib runs ("its lock is held" after drop)

Worktree `.worktrees/legacy-fork`, branch `team/legacy-fork`, base master 7a7be4b8. Mode: bug (reproduce first). Scope: `crates/vr-ide/src/legacy/**` only.

## Progress
- Read PAR-RED notes, `legacy/mod.rs` (remove_team, try_lock, lock_team), `legacy/leftovers.rs` (remove_with, read_accounts), `legacy/tests.rs`, `session_tests::{eventually, child_paused_before_exec_of}`.
- Hypothesis: same mechanism as PAR-RED. A test lets go of a lock (its own `hold` fd, or the pass's own lock when the pass returns) and runs the next pass at once; a child forked by another test thread while the lock fd was open keeps a copy of the open file description until its exec, so the next pass finds the lock held: `.lock is held` (a_folder_in_use_keeps_everything, iteration 2+ after iteration 1's pass let go of `team/.lock`) and `its account is in use` / `its lock is held` (an_account_in_use_is_skipped_and_reported, `accounts/.work.lock` from the test's `hold`, `ai-accounts.lock` / `ai-account-state.lock` from the first pass).
- Same shape found in two more tests (not yet seen red): `a_held_team_lock_keeps_everything_for_a_later_start` (drop(held) then a pass expecting Removed), `a_live_process_working_in_a_snapshot_keeps_everything` (pass 1 holds `team/.lock` during a real /proc scan, pass 2 expects Removed). Other multi-pass tests take no lock a previous step held (fresh state per loop iteration, or the lock file was removed/new).
- Decision (can a user hit it?): no, test isolation. Reasons:
  1. In one vr-ide process each legacy lock is taken by at most one pass per start: `at_start` takes `team/.lock` once (`remove_team`), and the AI data locks once (`Step::Remove`) or once after the user's answer (`start_removal`; the asking path only calls `leftovers::found` = `survey`, which takes no lock). The product never takes again a lock it let go a moment before, so a copy a terminal/git child forked meanwhile keeps until its exec cannot make this process skip anything.
  2. Another process: the locks are held for real by older windows (their children are theirs) or by a second new window's own pass, which holds them for its whole `/proc` scan (up to `procscan::DEADLINE`); a fork copy only lengthens an existing contention by the fork-exec gap, and the outcome is the designed one (team: silent `Kept`, the next start retries; AI data: skipped and said, a later start takes it). The module doc makes "taken exclusive without waiting first" a rule, so a product wait would change the design for no user-visible gain.
  3. Every lock fd a pass opens is `O_CLOEXEC` (`try_lock`, `open_checked_dir`, `sdir`); the new proof test pins that.
  In the tests the same process takes the same lock again within microseconds while other test threads fork all the time: that is the red.
- Fix plan (tests only): `flock_free` reads `/proc/locks` (never opens the lock file, so the check makes no copy of its own), `let_go(paths)` waits with `session_tests::eventually` (2 s) before a pass that retakes a lock just let go. Each changed test forks a child paused 300 ms before exec while the lock is held (`child_paused_before_exec`), so the case is reproduced in every run, not only under load. Proof test `a_child_forked_during_a_pass_lets_its_lock_go_at_its_exec` (child runs `/bin/sleep 6`) also checks the lock is still held right after the pass (validates the `/proc/locks` parser).
- Reproduction written (children in 4 tests, no wait yet); red run started (`red1.log`).

## Failure cases
- Fork-before-exec fd copy of a lock let go (test's own `hold` fd, a pass's own lock): tests `legacy/tests.rs::a_folder_in_use_keeps_everything`, `::an_account_in_use_is_skipped_and_reported`, `::a_held_team_lock_keeps_everything_for_a_later_start`, `::a_live_process_working_in_a_snapshot_keeps_everything` (each forks a paused child while the lock is held).
- Lock fd leaking into a child's program (not CLOEXEC): test `legacy/tests.rs::a_child_forked_during_a_pass_lets_its_lock_go_at_its_exec` (program runs 6 s > 2 s wait).
- A lock this process really keeps (leak in-process, after a panic): `let_go` stays false and fails after 2 s with "still locked"; the 4 tests' oracles are unchanged.
- A test that would hang instead of failing: `eventually` is bounded (2 s); each forked child runs `/bin/true` or `sleep 6` and is joined; `Live` kills its child on drop (also on a failed assertion).
- Another writer between check and write / crash halfway / server cases: n-a — no product code changed.
- Red (`red1.log`, filtered `legacy::tests`, children in, no wait): 50 passed, 4 failed, each with the seen symptom — `a_folder_in_use_keeps_everything` "team/.lock is held" (tests.rs:264), `a_held_team_lock_keeps_everything_for_a_later_start` left `Kept(".../team/.lock is held")` right `Removed`, `an_account_in_use_is_skipped_and_reported` skipped `[("accounts/work", "its account is in use"), ("ai-accounts", "its lock is held"), ...]` right `[]`, `a_live_process_working_in_a_snapshot_keeps_everything` second pass not Removed. Proof test ok.
- `let_go` added before each retaking pass. Green filtered (`green_filtered.log`): 54 passed, 0 failed.
- Proof test red by mutation (BASE-51): copy `qa-artifacts/LEGACY-FORK/mod.rs.orig`, `OFlags::CLOEXEC` removed from `try_lock` -> `a_child_forked_during_a_pass_lets_its_lock_go_at_its_exec` FAILED ".../team/.lock is still locked 2 s after it was let go" (`red_cloexec.log`); restored with `cp`, `cmp` identical.
- rustfmt --edition 2024 on `legacy/tests.rs` (one assert rewrapped), `--check` clean. Started clippy + 3 full `--lib` runs + 10x `legacy::tests` (bnzontv72).
- First evidence round (FORK_PAUSE 300 ms): clippy exit 0; full1..3 `legacy::tests` 54/54 ok each (1827/11, 1826/12, 1826/12 overall; failures all remote_*/explorer/terminal, not mine); 10x `legacy::tests` 54/54 each. Not-mine rerun once (`notmine.log`): 156 passed, 8 failed (listed below).
- Self-review: a paused child also copies every other test's descriptors for FORK_PAUSE, which makes any un-hardened lock check elsewhere more likely to go red. The next pass runs microseconds after the drop, so FORK_PAUSE lowered to 100 ms (the proof test keeps 500 ms for its "still held right after the pass" check). Red re-proved by mutation (`let_go` made a no-op; copy `tests.rs.orig`), then clippy + 3 full runs + 10x loop redone (b0k6xw1s4).
- Final evidence round (FORK_PAUSE 100 ms) done; nothing of mine left running (the only cargo seen meanwhile belonged to LOAD-TIME).

## Summary
- Files changed: `crates/vr-ide/src/legacy/tests.rs` only (109+/3-). No product code changed.
- Verdict: **test isolation, not a product defect** (reasons in Progress, "Decision"). The product never takes the same legacy lock again within a pass or a start, so a copy kept by a child forked before its exec cannot make this process skip anything. Contention with another process is real contention, and its designed outcome (silent `Kept` / skipped and said, retried at the next start) is the same with or without the copy. The module rule "taken exclusive without waiting first" stays as it is.
- Tests changed (oracles unchanged; each now also forks a child paused `FORK_PAUSE` before its exec while the lock is held, so the race is reproduced in every run, then `let_go` waits for the lock before the retaking pass):
  - `legacy::tests::a_folder_in_use_keeps_everything` (seen red: ".lock is held")
  - `legacy::tests::an_account_in_use_is_skipped_and_reported` (seen red: "its lock is held")
  - `legacy::tests::a_held_team_lock_keeps_everything_for_a_later_start` (same shape)
  - `legacy::tests::a_live_process_working_in_a_snapshot_keeps_everything` (same shape)
- Tests added: `legacy::tests::a_child_forked_during_a_pass_lets_its_lock_go_at_its_exec`. A pass holding `team/.lock` forks a child paused 500 ms whose program is `/bin/sleep 6`. Right after the pass the lock is still held (this also checks that `flock_free` sees a real flock), and it is free within 2 s, while `sleep` still runs. Red when `OFlags::CLOEXEC` is removed from `try_lock`.
- Helpers (test-only): `flock_free(path)` (`/proc/locks`, matched by `major:minor:inode`; never opens the lock file), `let_go(paths)` (`session_tests::eventually` over it), `FORK_PAUSE` 100 ms. `session_tests.rs` not edited.
- Deviations: two more tests fixed than the brief named (same shape, same file). FORK_PAUSE lowered from 300 to 100 ms after self-review; the red and green evidence below is from 100 ms.

## Root cause
A legacy test let go of a lock (its own `hold` fd, or the lock a pass holds until it returns) and at once ran a pass that takes the same lock exclusive, without waiting (by design). Other test threads fork all the time. A child forked while the fd was open holds a copy of the open file description until its exec closes it (O_CLOEXEC), so the next pass finds the lock held: `Kept("…/team/.lock is held")`, or skipped with "its account is in use" / "its lock is held". This is the PAR-RED mechanism.

## Why no oracle is loosened
- Every assertion of the four tests is unchanged. The wait sits only before a pass that retakes a lock just let go, and it reads `/proc/locks`, so it adds no fd of its own.
- A real leak still fails. A lock this process keeps (an fd never closed, or kept after a panic) stays in `/proc/locks`, and `let_go` fails after 2 s with "still locked 2 s after it was let go". A lock fd that is not close-on-exec stays held by the child's program: the proof test's `sleep 6` outlives the 2 s wait (shown red by mutation).
- No hang: `eventually` is bounded at 2 s, forked children run `/bin/true` (or `sleep 6`) and are joined, and `Live` kills its child on drop.
- `flock_free` matches the device too. On a file system whose `st_dev` differs from the one `/proc/locks` prints (btrfs subvolumes), the proof test's "still held right after the pass" check fails loudly instead of the wait passing for nothing.

## Out-of-scope issues noticed (not mine)
Red in the full parallel runs, in code this task did not touch. These are remote place, explorer, git, terminal, syntax, cleanup timing budgets and snapshot tests; none goes through `legacy`.
- Rerun once (`notmine.log`, filtered: 156 passed, 8 failed), still red:
  - `remote_explorer_tests::remote_explorer_delete_asks_delete_permanently_on_host_and_deletes_on_the_server`: "File operation on devbox: waiting for the server…"
  - `remote_explorer_tests::remote_explorer_operations_change_the_server_and_never_the_decoy`: the same
  - `commands::terminal::remote::tests::remote_terminal_closing_the_tab_drops_the_link_control_when_its_signals_are_lost`: "the copy outlived its tab"
  - `remote_connect_ws_tests::remote_connect_ws_added_notice_shows_server_names_safely`: "Add Folder …: waiting for the file system"
  - `remote_file_tests::remote_file_link_prompt_in_vietnamese_at_80x24`: snapshot `remote_file_link_prompt_vi_80x24`
  - `remote_explorer_tests::remote_explorer_marks_a_missing_root_from_the_server_answer`: `["SSH: devbox", "ws"] /`
  - `remote_explorer_tests::remote_explorer_rereads_a_late_listing_once_per_announcement`: "reading…" row left
  - `remote_explorer_tests::remote_explorer_new_file_on_a_disconnected_place_is_refused_before_the_prompt`: wait_for active_doc
- Red in the g1..g3 runs only, all on time budgets under load (g1 218 s, g3 198 s against about 150 s):
  - `cleanup::tests::a_real_200k_tree_with_a_2_s_box_returns_within_2_3_s`: "2.332883831s"
  - `cleanup::cat::docker::tests::hostile_and_malformed_output_is_handled_safely`: "21.02210224s"
  - `syntax_tests::a_frame_cut_by_the_query_budget_asks_for_one_follow_up`: "an uncut frame asks for nothing"
  - `language_snapshot_tests::vue_embeds_typescript_and_css`: a colour mismatch
  - plus remote_lifecycle_tests, remote_git_tests, remote_forget_tests, remote_search_tests and `explorer_tests::drop_nested_keeps_order_and_scales`, the same families PAR-RED listed as not mine.

## Commands run + result (trimmed)
```
# red1 (children in 4 tests, no wait, FORK_PAUSE 300 ms), filtered legacy::tests
a_folder_in_use_keeps_everything: /tmp/.../vr-ide/team/.lock is held
a_held_team_lock_keeps_everything_for_a_later_start: left Kept(".../team/.lock is held") right Removed(["team", "ai-run-log"])
an_account_in_use_is_skipped_and_reported: left [("accounts/work", "its account is in use"), ("ai-accounts", "its lock is held"), ...] right []
a_live_process_working_in_a_snapshot_keeps_everything: matches!(remove_team(..), Removed(_)) failed
test result: FAILED. 50 passed; 4 failed
# red_cloexec (OFlags::CLOEXEC removed from try_lock; copy mod.rs.orig; restored with cp, cmp identical)
a_child_forked_during_a_pass_lets_its_lock_go_at_its_exec: .../team/.lock is still locked 2 s after it was let go
# red_nowait (FORK_PAUSE 100 ms, let_go made a no-op; copy tests.rs.orig; restored with cp, cmp identical)
the same 4 tests FAILED with the same messages; test result: FAILED. 50 passed; 4 failed
# rustfmt --edition 2024 --check crates/vr-ide/src/legacy/tests.rs -> clean
# cargo clippy -p vr-ide --all-targets --locked -- -D warnings -> exit 0 (clippy.log, clippy2.log)
# full parallel cargo test -p vr-ide --lib --locked (via run-heavy), FORK_PAUSE 100 ms:
g1: 1819 passed; 19 failed (218 s)   legacy::tests 54/54 ok
g2: 1826 passed; 12 failed (166 s)   legacy::tests 54/54 ok
g3: 1820 passed; 18 failed (198 s)   legacy::tests 54/54 ok
# earlier round at 300 ms: full1..3 1827/11, 1826/12, 1826/12, legacy::tests 54/54 ok each
# cargo test -p vr-ide --lib --locked legacy::tests, 10x (l1..l10): ok. 54 passed; 0 failed (6.53-6.59 s each)
```
Logs: `$TEAM_WS/qa-artifacts/LEGACY-FORK/{red1,green_filtered,red_cloexec,red_nowait,clippy,clippy2,full1..3,g1..3,loop1..10,l1..10,notmine}.log`. The build dir `$TEAM_WS/qa-artifacts/LEGACY-FORK/target` is kept for the reviewer; remove that folder only.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| bounded wait for a lock let go | `session_tests.rs`, PAR-RED notes | reused `session_tests::eventually` |
| child holding fds between fork and exec | `session_tests.rs` | reused `child_paused_before_exec` / `child_paused_before_exec_of` |
| lock-free check | `ssh/tests.rs::list_lock_free`, `legacy/tests.rs::free_to_take` | both open and flock the file (one more fd a fork could copy); wrote `flock_free` over `/proc/locks` |
| test "lock held" helper | `legacy/tests.rs::hold` | reused |

## Self-review
- The diff touches `legacy/tests.rs` only, so no product path changed. `git status`: one modified file.
- The forked children copy every fd of the test process, other tests' fds included, for `FORK_PAUSE`. That is why it was lowered to 100 ms, still far past the microseconds between the drop and the retaking pass (red at 100 ms shown). The proof test's 500 ms is needed for its "still held right after the pass" check.
- In `a_live_process_working_in_a_snapshot_keeps_everything` the child is forked after `real_scan_of`, so the scan never sees it.
- `let_go` lists every lock the retaking pass takes that an earlier step held. In `an_account_in_use…`: `.work.lock` (the test's hold), `ai-accounts.lock` and `ai-account-state.lock` (kept by pass 1). `.home.lock` was removed by pass 1, so a later one is a new inode.
- The other multi-pass tests retake no lock an earlier step held (fresh state per loop iteration, or a new lock file), checked one by one.
- Comments say what the code does; lines are at most 100 columns; rustfmt is clean.

## Rule compliance
`rule-checks.sh notes-table` accepts every row except USER-20 and USER-21: they must repeat the exact rule text from `user-rules.md`, and reading that file was refused to this agent (permission denied). The quotes below are PAR-RED's wording; the leader can replace them with the exact text. The work behind both rows was done.
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | one test file, only the four retaking tests, the proof test and two helpers |
| BASE-3 | pass | red1 (4 red with the seen messages) before the wait; proof test red by CLOEXEC mutation; red_nowait at 100 ms |
| BASE-6 | pass | comments describe behaviour, no history |
| BASE-14 | pass | long runs as background tasks, no polling loops |
| BASE-16 | pass | Reuse table: `eventually`, `child_paused_before_exec[_of]`, `hold` reused |
| BASE-19 | pass | notes created before the first change, progress lines kept |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | n-a | the workspace guard is the leader's gate; the brief asked for rustfmt on the changed file + clippy -p vr-ide, both clean |
| BASE-38 | pass | rustfmt only on `legacy/tests.rs` |
| BASE-51 | pass | mutations made on copies `qa-artifacts/LEGACY-FORK/{mod.rs,tests.rs}.orig`, restored with `cp`, `cmp` identical |
| BASE-54 | pass | builds and logs only in `$TEAM_WS/qa-artifacts/LEGACY-FORK` |
| COST-1 | pass | every cargo command through run-heavy.sh, one at a time |
| COST-5 | pass | nothing of mine left running (the forked `sleep 6` children are joined; the cargo seen later was LOAD-TIME's) |
| COST-26 | pass | filtered `legacy::tests` + the 3 full `--lib` runs the brief asked for + one filtered not-mine rerun |
| COST-31 | pass | ## Failure cases filled before the code |
| USER-20 | pass | USER-20 "one cargo process at a time, through run-heavy; nothing broader than `cargo test -p vr-ide --lib`": every cargo command through run-heavy, one at a time, nothing broader than `-p vr-ide --lib` / clippy -p vr-ide |
| USER-21 | pass | USER-21 "no names of the user's other projects, hosts, accounts or company — neutral placeholders": only the tests' existing neutral placeholders (devbox, work, home) |

## Paused
- 00:33 QC (sonnet) paused: diff check done (only legacy/tests.rs changed, no assertion edited; AC-2, AC-3 look met); cargo runs not finished (first try lacked cargo on PATH, rerun stopped; partial qc_*.log). Next: fresh qc reruns qc.sh with PATH=$HOME/.cargo/bin:$PATH, writes 05_qc_report.md verdict; then quick pass for the review minor (flock_free dev → inode), reviewer re-check, merge.

## Quick pass (review minor)
`flock_free` in `crates/vr-ide/src/legacy/tests.rs` now matches `/proc/locks` FLOCK lines on the inode field alone, since the printed device differs from `st_dev` on btrfs and overlayfs. A same-inode lock on another device only lengthens or fails the wait; it never passes falsely.
Tests: `legacy::tests` 54 passed, 3 runs through run-heavy. Guard (`cargo fmt --all --check`, clippy `-D warnings`) clean.
Not committed: the BASE-24 guard denies `git add`; the leader stages and commits.

## Rule compliance
| Rule set | pass | n-a |
|---|---|---|
| BASE | all | none |
| COST | all | none |
