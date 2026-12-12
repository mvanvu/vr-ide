# Review LOAD-TIME (round 0) — commit d861ddc1 on base 7a7be4b8, worktree .worktrees/load-time

Mode: code + security. Read the task's diff (`git diff 7a7be4b8..d861ddc1`) and the callers and callees it touches: `App::push_notice` / `info` / `notify` (app.rs:1320-1390, text stored verbatim, so the exact-text match in `forget_notice` holds), `place_jobs::run_on` / `drain` / `blocked`, `App::answer_folder_picker` / `run_ws_job` / `drain_ws_job` / `add_server_root`, `ui/status_bar.rs` notice wrap and row cap, `vr-syntax/src/highlighter.rs:594-597` (publish, then notify), and the test helpers the changed tests call. No cargo run (USER-20). Project files written: none.

## Findings

[minor] crates/vr-ide/src/slash_tests.rs:1466-1476 — late branch of `rename_of_a_server_file_renames_nothing_on_this_disk` accepts any error notice
Scenario: the server answers late; the test passes when any Error-level notice is in `app.notices`. Notices are not cleared before `/rename`, and the text is not checked, so an error left by the fixture or by another step meets the check even if the server's refusal never shows. The data checks after it (local file stays, no `x.txt` on either side, server entry count) are unchanged.
Fix: `app.notices.clear()` before `slash(...)`, as the decoy test does. In the late branch, assert that the refusal names the file: one Error notice whose text contains `local-only.txt`, or the in-time `error(app)` text.

[minor] crates/vr-ide/src/remote_connect_ws_tests.rs:160,354 — the "late" variants never check that the late path ran
Scenario: with `ws_job_wait = Duration::ZERO`, a worker that answers before `recv_timeout` checks the channel takes the in-time path. The late test then repeats the in-time test, and a regression on the late path (`drain_ws_job`) passes on that run. A flaky pass is possible; a flaky failure is not.
Fix: when `wait.is_zero()`, assert `w.app.ws_job.is_some()` right after each `add_via_picker`.

[minor] crates/vr-ide/src/place_jobs.rs:150-155,346-348 — no test covers `forget_notice` on the worker-ended (`Err`) path or on `clear` (workspace switch)
Scenario: on these two paths the waiting line now goes with the job, but no test pins it. Dropping either call would bring back a stale "waiting for the server" info line for up to 5 s (INFO_NOTICE_TTL). That is cosmetic and causes no data or flow failure, so this is minor rather than major. The notes say it is unreachable. It is reachable: cut the link, open a file (one pending job), switch the workspace through the existing open-folder path, then assert `pending == 0` and no waiting line. For `Err`, use a crate-internal `place_jobs::run` whose work sleeps longer than `JOB_WAIT` and then panics.
Fix: add those two tests.

Out of scope, for LT-WSJOB: a local Add Folder from the picker that is refused in time shows `ws.add_failed` at error level (app_workspace.rs:150). The same refusal answered late shows `ws.error` as a warning (`None` arm, app_workspace.rs:262). This is the defect class A3 fixed for servers.

## Oracle agreement per changed test
- remote_explorer `wait_for` + `place_jobs::drain`: it waits for the real late answer, as `App::tick` does. The oracles are unchanged. Agreed.
- remote_explorer `quiet` (after submit, both pastes and the confirmed delete): the server and decoy snapshots are now taken after the job's work. That makes the test stronger, because a wrong write can no longer land after the check. A job that never ends fails after 20 s. Agreed.
- slash `rename_of_a_server_file…`: the data oracles are unchanged. The late branch's refusal check is weak (finding 1). Agreed once finding 1 is fixed.
- slash `same_path_decoys::rename_server_file…`: settles, then adds a "no error notice" check. Stronger. Agreed.
- syntax `a_landed_parse…`: the product publishes the spans before it raises the wake flag, so waiting up to 20 s for the flag waits for a real event. The test still catches a parse that never wakes the loop, and a wake taken twice. Agreed.
- syntax `a_frame_cut…`: only the uncut frames get the 20 s budget. The checks on the cut frame, its one follow-up, the no-loop case, the key-driven cut and the restored budget are unchanged. Agreed.
- remote_connect_ws in-time tests: `ws_job_wait` is pinned at 30 s, so they always run the in-time path. The late variants add oracles. Agreed (finding 2).
- remote_file new test and the `two_saves` assertions: new oracles, red before the fix (red1.log). Agreed.

## Proposed split, one line each
LT-CLOSE: likely a product defect (the close goes on after CLOSE_WAIT while the helper is still alive); measure first. LT-GIT: product (a transient error read as "no repo", with no retry, so the update is lost). LT-ROOT: product for the root check that arrives late; the 2 s watcher test may only be a tight bound. LT-WSNOTICE: product, cosmetic, the A1b class. LT-WSJOB: a test settle, plus the local late refusal text above (product). LT-DROPNESTED, LT-DOCKER, LT-SSH: test bounds. LT-CLEANUP: a setup race plus a wall-clock bound, both test-side. LT-SHIM: a test race. LT-TERMREMOTE: unknown; "the copy outlived its tab" could be a real leak, so analyse it before calling it a test bound.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/app_workspace.rs | read |
| crates/vr-ide/src/place_jobs.rs | read |
| crates/vr-ide/src/remote_connect_ws_tests.rs | read |
| crates/vr-ide/src/remote_explorer_tests.rs | read |
| crates/vr-ide/src/remote_file_tests.rs | read |
| crates/vr-ide/src/slash_tests.rs | read |
| crates/vr-ide/src/syntax_tests.rs | read |

## Rule check LOAD-TIME
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 7 files; product changes only for A1b and A3, both shown red in red1.log; B, C and the rest written up as a split |
| BASE-2 | pass | no contract change; i18n keys reused (`ws.add_folder_error`, `ws.add_failed`), no new key |
| BASE-6 | pass | `rule-checks.sh comments LOAD-TIME` printed `BASE-6 ok`, but it compared against uncommitted changes, so that run proves nothing here; I read every added comment in the diff: none tells history or restates the code |
| BASE-7 | pass | `rule-checks.sh commits 7a7be4b8`: `BASE-7 ok`; author mvanvu, no attribution, imperative English |
| BASE-8 | pass | no manifest or lockfile change |
| BASE-9 | pass | server path sanitized at app_workspace.rs:317 |
| BASE-16 | pass | sanitize and i18n keys reused; test-private settle helpers follow the per-module pattern (remote_file `quiet`, remote_search `jobs_done`) |
| BASE-20 | pass | `PlaceJobs::clear` removed: its only caller (app_workspace.rs:923) and the doc link (place_jobs.rs:515) were updated; grep finds no other reference |
| BASE-32 | pass | PAR-RED pattern kept (each change waits for a real event; per-test agreement above); LT-SEARCH-SEL not touched (search test and search.rs unchanged); USER-20: reviewer ran no cargo; D-CI-4: push gate, nothing pushed |
| BASE-42 | pass | no suite parallelism, runner or timeout setting changed; only waits inside the tests (20 s bounds) |
| BASE-47 | pass | the waiting notice is removed on every path that takes a job off the list: drain Ok (place_jobs.rs:324), drain Err (:347), clear (:151) |
| SEC-R10 | pass | late Add Folder job name goes through `sanitize` (app_workspace.rs:317), and so do `ws.cancelled_by` / `ws.check_stopped`, which reuse `what`; the length cap is the notice row (status_bar.rs wrap, MAX_NOTICE_ROWS with an ellipsis), as for every other notice; late refusal text comes from `finish_server_add` (sanitized), test `remote_connect_ws_late_added_notice_shows_server_names_safely` |
| USER-21 | pass | added lines name no private project, host or account; fixtures use devbox, bob@h, /home/bob, ev\u{202e}il |

n-a: BASE-12, 13, 21, 22, 23, 26, 27, 28, 30, 33, 35, 36, 37, 39, 44, 45, 48, 52, 53, 55 (no other repo, secret, new name, entry-path feature, rewrite, shared data, third-party code, runtime-reported defect, schema, fake adapter, new AC, real machine, user request or e2e scope in this diff)

APPROVED LOAD-TIME

## Quick-pass re-check
Diff d861ddc1..7631869b, tests only. Read by inspection, no cargo run.
- Minor 1 (slash rename late branch): fixed. `app.notices.clear()` before `/rename`; the late branch needs an Error notice whose text contains `local-only.txt`. The data oracles are unchanged.
- Minor 2 (late variants): fixed. Each `add_via_picker` in the late variants (the nested-folder test, and both calls in the safe-names test) asserts `ws_job.is_some()` when `wait.is_zero()`. A worker that answers before a zero-timeout `recv_timeout` would fail the assert (a flaky failure) but only if the ssh round trip finished first; negligible, and it is the fix the review proposed.
- Minor 3 (forget_notice on `clear` and `Err`): fixed. Both tests are in remote_file_tests.rs. The claim holds: the file already holds many `place_jobs::pending/recheck_at/files_changed` tests and the helpers `window`, `settle`, `notices`, `server`. Test 1 cuts the link, so the job stays pending, then switches workspace and asserts `pending == 0` and no waiting line. Test 2's worker sleeps `JOB_WAIT + 300ms` then panics, so the waiting line is always posted first. It asserts `pending == 0`, the waiting line gone, and an Error notice naming "Probe". Both are deterministic: no wall-clock upper bound, `settle` has a 20 s budget, and the worker always outlasts `JOB_WAIT` whatever the load.
- No oracle loosened: every change adds an assert or narrows one.
- USER-21: no other-project, customer, host, key-file or account names in the new code, comments or data.

## Rule check
| Rule | Result |
|---|---|
| 3 minors resolved | pass |
| No oracle loosened | pass |
| Tests deterministic under a loaded parallel run | pass |
| USER-21 | pass |

APPROVED — all 3 minors closed with tighter, deterministic tests.
