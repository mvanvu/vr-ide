# Review LT-GIT (commit 4e6be883, team/lt-git)

Tools available: Read, Bash (read-only use), Write (this file only), Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/remote_git_tests.rs:912 — no test bounds the marks and inline-blame retries, and their bound depends on the order of steps in a tick
Scenario: marks and inline blame are not retried by sending a request. `retry_due` drops the "asked" mark (git.rs:1789, `asked_blame = None`), and `schedule` sends the request again. The try count survives only because `schedule` runs in the same tick, after `retry_due` (git.rs:1818-1819). If the request goes out on a later tick, `retry_due`'s `retain` finds no matching asked key, drops the `Retry` entry, and the next failure starts again at tries=1. A git that always times out on `ls-files`/`blame` would then be asked again about every 1 s with no end: the "storm on a permanently broken repo" from the brief. This is correct today (I traced `schedule`: the same file and version stay `stable`, so it re-asks in the same tick). But nothing guards it. The bounded test uses only the `--show-toplevel` and `symbolic-ref` markers. The marks and blame tests fail only once (`fails = 1`). So a mutant that swaps `retry_due`/`schedule`, or that adds a gate to `schedule`'s ask, passes all 5 new tests. The notes' failure case "retries bounded, for discovery and reads" points to a test that does not cover these two reads (COST-31).
Fix: add the marks (`ls-files`, `usize::MAX`, `Io`) and inline blame (`blame`, `usize::MAX`, `Timeout`) cases to `remote_git_a_git_that_keeps_timing_out_is_tried_a_bounded_number_of_times`. Use markers only these reads use. Assert `seen == 1 + RETRY_TRIES` after a `tick_for` window with the file active, and show it red on the swap mutant. Optionally add a one-line comment at git.rs:1818 saying `retry_due` must run before `schedule`.

[minor] crates/vr-ide/src/git.rs:1549 — the unborn `.git` event path resets `tries` but leaves `retry_at`
Scenario: a discovery times out, so `retry_at = t+1s`. A `.git` event then starts a new discovery, and it answers "no repo" (not retryable) before t+1s. The old `retry_at` still fires and runs one extra discovery. `root_git_changed` (git.rs ~1513) clears both fields, so the two "new input" paths disagree. The extra discovery happens only once, never in a loop.
Fix: also set `git.roots[i].retry_at = None` there.

[minor] $TEAM_WS/04_dev_LT-GIT.md — `## Failure cases` / `## Reuse` evidence is inaccurate or incomplete
Scenario: the case "input changes while a retry waits (root removed …)" is said to be "covered by the bounded test and the existing root-removal tests". Neither one removes a root or a file while a retry is pending. The code is safe by construction: `retry_at` lives on `RootGit`, and `retain` prunes `ReadKey` entries whose repo or asked key is gone. Also, the `## Reuse` row still says `(pending)`. I checked: `vr-remote` `Supervisor` `BACKOFF` is a thread/clock-driven link retry and does not fit a per-key retry driven by ticks, so this is no reuse defect.
Fix: change the case to "structural (record lives on RootGit / pruned by retain); no separate test", or add a test. Fill in the Reuse row.

Checked and sound: no wait on the UI thread (`retry_due` only compares `Instant`s, spawns or sends; the loop polls every 50 ms, so the 1/2/4 s delays fire on time). The bound is 1+3 calls for each discovery and for each Head/AB key, and the counter resets only on new input (`.git` event, new text version, `forget_*`). Stale answers are blocked by the discovery generation and by the worker's `Superseded`. A `.git` change prunes Head/AB keys, and `forget_repo` makes `retain` prune Marks/Blame keys. Folder removal and `shutdown` drop all retry state. Only `Timeout`/`Io` are retried, and `Failed`/`GitNotFound`/`Refused` behave as before.

Oracle (WAIT 15 s → 60 s), one decision per changed wait:
- `git_tests::wait` (git_tests, remote_git_tests, blame_column_tests): **agree**. It is a liveness bound only; a lost update still fails, after 60 s instead of 15 s. Its one speed-sensitive user, `a_slow_blame_of_another_tab_never_holds_back_this_one`, keeps its own `elapsed < 20 s` against a 30 s sleeping blame, so "this tab waited for the other" is still caught. `a_busy_git_folder…` (12 s), `a_hung_discovery…` (15 s / 2 s) and `git_never_runs_on_the_ui_thread` (gate file) do not use it.
- `git_tests::wait_blame`: **agree**. It checks that blame arrives at a fixed fake clock; no defect class depended on 15 s.
- `remote_git_tests::wait_watched`: **agree**. It is liveness of a watch; the panic message still names what was watched.

## Files read
- `git -C .worktrees/lt-git show 4e6be883` (whole diff)
- crates/vr-ide/src/git.rs (request, shutdown/forget_*, set_roots, discover, drain_discovered, root_git_changed, drain_git_events, drain_responses, retry_*, tick_git, schedule)
- crates/vr-ide/src/git_tests.rs (wait, hung-discovery, ui-thread, welcome-branch tests)
- crates/vr-ide/src/remote_git_tests.rs (new tests, wait_place_marks, wait_watched)
- crates/vr-ide/src/blame_column_tests.rs (wait users, slow/busy blame tests)
- crates/vr-ide/src/event_loop.rs (background_pass, POLL)
- crates/vr-git/src/lib.rs (GitError)
- .ai-dev-team/capabilities.md (grep retry/backoff)
- $TEAM_WS/04_dev_LT-GIT.md

## Rule check LT-GIT
| Rule | Status | Evidence |
|---|---|---|
| BASE (correctness) | pass | the retry paths traced above; bounded, input-keyed, generation/Superseded-guarded |
| BASE (no dead code) | pass | every new field/fn has a reader (`Discovered.retry`, `RootGit.tries/retry_at`, `retries`, `retry_delay`) |
| BASE (no history comments) | pass | the new comments describe behaviour; `WAIT` gives the measured reason the brief asks for; no task ids |
| BASE-16 reuse | pass | no tick-driven retry helper exists; the Supervisor backoff does not fit (notes row still `(pending)`, minor) |
| LIFE (concurrency) | pass | discovery generation; worker `Superseded`; `.git` change and forget prune keys |
| LIFE (retries bounded) | pass (code) / fail (test) | code bound is 3 for every key; the marks/blame bound has no test and depends on tick order (major) |
| LIFE (liveness of git reads) | pass | 50 ms poll ticks; reads that time out are asked again at 1/2/4 s; after that only new input asks again |
| LIFE (UI thread) | pass | `retry_due` does no blocking work; `git_never_runs_on_the_ui_thread` unchanged |
| COST-31 | fail | "unbounded retry" case claimed for reads but tested only for discovery/Head/AB; the input-change case cites tests that do not exercise a pending retry |
| Oracle (WAIT 15→60 s) | agree | one decision per changed wait, above |

CHANGES_REQUESTED LT-GIT

## Round 1 re-check (13da0940)

Base checked: `git log --oneline -4` = 13da0940, 4e6be883, 0ac123e6 (task base), d9e09e60. Worktree clean (`git status --short` empty). Read only the round diff, plus the code it touches.

### Round-0 findings
- [major] marks / inline-blame bound: **closed**. The developer's correction holds. Tick order is `drain_responses → retry_due → schedule` (git.rs:1837-1841). With the swap alone, `retry_due` releases the asked mark at the end of tick N, and `schedule` sets it again at the start of tick N+1. That happens before the next `retain`, so the record survives while the file stays shown. My round-0 claim that the swap mutant breaks the bound was wrong. The real hole was a try that falls due while the tab is hidden: `schedule` returns early, the next `retain` saw no asked mark and dropped the record, and every time the file was shown again the count started from zero. The fix (git.rs:1779-1792) keeps a record whose path has no asked mark while its repo is live. The bound therefore no longer depends on tick order or on the file being shown. I traced the new test `remote_git_a_read_due_while_its_tab_is_hidden_keeps_its_tries` on the base. Each round, showing the file asks with a fresh count, the failure is drained while the tab is hidden, the try is released, and the record is dropped on the next tick. The count grows without limit (notes: 12 vs 4). On the fix, the 4th failure leaves `tries == 3`, `due None` and the asked mark set, so no further round asks. The bounded test now also covers `ls-files`/`Io` and `blame`/`Timeout` with the file shown. Inline blame is on only for the `blame` marker, because the vr-git inline blame also runs `ls-files`.
- [minor] unborn `.git` `retry_at`: **closed** (git.rs:1562).
- [minor] notes: **closed**. The input-change case is now marked structural and says where each record lives and what prunes it. The `## Reuse` row is filled in.

### New state introduced: a released record outlives its asked mark
I looked for a record that this change could keep stale. Every place that clears an asked mark outside `retry_due` now also drops the matching retries: `forget_repo`, `forget_doc` and `forget_path` call `drop_text_retries`, and `shutdown` calls `clear`. Grep of `asked_marks`/`asked_blame`: the only other writers are `schedule` (insert) and `retry_due` (release). A new version or serial asked for the path makes the asked mark differ, so the old key is pruned. An exhausted record keeps its asked mark, so it does not ask again. A released record left behind (inline blame turned off, a file never shown again) holds only a count. Its `due` is None and `forget_doc` on close drops it. At most one record exists per open path, and it never sends a request. No new defect found.

[minor] crates/vr-ide/src/remote_git_tests.rs:966 — the hidden-tab test's doc says switching tabs "never starts the count over", which does not hold for inline blame between two real files
Scenario: `asked_blame` holds one value for the whole place. Showing another file of the same repo asks for its inline blame, so `retain` prunes the `Blame` record of the first file. Coming back starts that file at tries 0. This costs at most 4 calls per tab switch, and only on a user action. Before this task, every switch asked inline blame again too, so there is no storm and no visible behaviour. Only the claim is too wide: the test uses an untitled tab, so it does not exercise this path.
Fix: say "while no other file's inline blame is asked" in the test doc and in the `retry_due` comment, or leave it as is. This finding does not block.

### Oracle
`WAIT` and the git_tests helpers are not in the round diff. The round-0 agreement (15 → 60 s) stands.

## Files read (round 1)
- `git show 13da0940` (round diff); `git diff 0ac123e6..13da0940 --stat`
- crates/vr-ide/src/git.rs: `GitState` fields, `shutdown`, `forget_repo`, `drop_text_retries`, `forget_doc`, `forget_path`, `drain_git_events` tail, `drain_responses`, `retry_*`, `tick_git` order, `schedule`
- crates/vr-ide/src/remote_git_tests.rs: `window` (retry 0), `FailFirst`, `failing_place`, `TEXT_READS`, the bounded test and the hidden-tab test
- $TEAM_WS/04_dev_LT-GIT.md (round 1 sections)

## Rule check LT-GIT (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | round diff touches only git.rs and remote_git_tests.rs (the row's files); worktree clean; no edit on the shared tree |
| COST-31 | pass | each named case has a test that is red without the fix: lost update ×4 (red on the `retryable → false` mutant), bounded discovery/Head/AB/marks/blame, hidden-tab (red 12 vs 4 on the base and on base+swap, traced above); input-change and shutdown are structural with the pruning sites named, and I checked them in the code |
| BASE-32 | pass | D-NOAI-12 kept: nothing merged or pushed by the developer; the merge waits for the verdicts |
| Round-0 findings | pass | 1 major + 2 minor closed, above |
| Oracle (WAIT 15→60 s) | agree | unchanged in this round |

APPROVED
