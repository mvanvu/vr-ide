# Review S7 quick pass 1 (commit 99eecb2)

Verdict: **APPROVED** (1 minor doc finding, nothing blocking)

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/place_jobs.rs | read (diff; also `defer`, `run_on`, `drain`, `Typed::apply`, `finish_open`, `PlaceJobs::clear` followed) |
| crates/vr-ide/src/commands/search.rs | read (diff; `ReplaceGate`, `before_tab_opens`, `open_result`, `tab_of`, `place_target` followed) |
| crates/vr-ide/src/ui/tabs.rs | read |
| crates/vr-ide/src/ui/search_panel.rs | read |
| crates/vr-ide/src/explorer_tests.rs | read |
| crates/vr-ide/src/remote_search_tests.rs | read |
| qa-artifacts/S7/qp1/* | read (run1-3 logs, run2.sh; committed search.rs and place_jobs.rs are identical to the tested `.fixed` copies) |

## Findings

1. [minor] crates/vr-ide/src/place_jobs.rs:500-503: the doc comment of `open_at_then` is wrong about when `done` is skipped.
   It says `done` is "dropped uncalled only when a server's worker could not run at all". It is also dropped when `PlaceJobs::clear` (app_workspace.rs:1082, 1127: workspace switch, disconnect) throws away a queued (`defer`) open, or a Running job whose answer never gets applied.
   Scenario: a future caller of the shared API trusts "exactly once" to release a lock or reservation. A workspace switch drops the queued open, so the release never runs. For today's only caller this changes nothing: the claim is LOCAL-only and lives on the replace job's gate.
   Fix: list every path that drops `done` uncalled (worker could not start or stopped, `PlaceJobs::clear`).

## Focus answers
1. `open_at_then`: `done` runs at most once on every path, because it is `FnOnce` and moved along a single path. It runs exactly once in these cases:
   - Already open: `done(true)`.
   - Immediate finish, both LOCAL inline and remote within `JOB_WAIT`: after `finish_open`.
   - Late finish: from `Typed::apply`, which calls `then` only when an answer is held.
   - Queued: the deferred closure calls `open_at_then` again with the same `done`.
   - Error, including the `ask_outside` question: `opened=false`.
   - Tab closed meanwhile: `find` is evaluated right after `finish_open`, so there is no gap.

   `done` is skipped (thread spawn failed, worker disconnected, queue cleared) only on paths a LOCAL claim never takes, except `clear` (finding 1).

   Release vs re-claim: the claim set is not refcounted, but a second opener of the same path gets `Some(false)` and no release token. The only release then comes from our open, which checks `find(LOCAL, path)`, so a tab opened by the other opener counts as opened. I found no reachable race.

   Existing callers (`open_remote`, file.rs:724) see no behaviour change: same returns, same notices, a no-op `done`, and only an extra read-only `find`.
2. The explorer branch stays B5-neutral. Without sections, every row has `place == explorer.place == window_place()` (explorer.rs:995-1003). So the filter always passes and `root_in(row.place)` equals the old `root_in(window_place())`. Only an SSH section row changes: it now gives `None`, so the search covers every folder of the active place. That is the accepted S10a gap.
3. `place_tag_text` is equivalent to both old bodies. `place_target` returns `None` for LOCAL and uses `NO_TARGET` plus `sanitize` otherwise. The tab bar keeps its `mixed` rule and the panel keeps its "not the window place" rule.
4. The adopted QC tests assert real things:
   - Test 1: `any(LOCALDECOY)` guards the `all` checks against an empty list, and the second search expects exactly one hit.
   - Test 2: checks the notice count delta, the bytes and the mtimes.
   - Test 3: `groups.is_empty()` would fail if the search fell back to the local disk, because the local `a.txt` contains `needle`.

   Only the zero-syscall proof is gone, and QC's strace artifact still covers it. All three new tests run in run1/run3 (the `search` filter): 341 passed.
5. Running `git show 99eecb2 | grep -nE '\|\| true|&& false'` printed nothing (exit 1).

## Rule check S7 qp1
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2 (folder scope by the row's place) | pass | search.rs:1139-1146; test `workspace_folder_scope_takes_the_explorer_rows_place`, red in run2 |
| Replace claim released when no tab opened | pass | search.rs:1235-1240 plus place_jobs.rs:536-544; test `a_queued_local_result_open_that_fails_releases_its_replace_claim`, red in run2 |
| B5 | pass | focus 2 |
| SEC-S8 tag | pass | single `tabs::place_tag_text`; sanitized and cut to 15 cells plus `:` |
| BASE-16 (earlier minor 2) | pass | duplicated tag body and `TAG_WIDTH` removed from search_panel.rs |
| BASE-51 red proofs | pass | run2.log: 2 FAILED; restored copies identical to the commit |
| No test or assert weakened | pass | additions only in the test files |
| `\|\| true` / `&& false` | pass | empty |
| USER-13 | pass | scope and claim release are decided in code (`find`, place filter) |
| D125 | pass | no account, credential or state store read |
