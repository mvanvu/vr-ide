# LOAD-TIME vr-ide lib tests red only under full parallel load on 32 threads

Worktree `.worktrees/load-time`, branch `team/load-time`, base master 7a7be4b8. Mode: bug (reproduce first). Not touching `crates/vr-ide/src/legacy/**` (LEGACY-FORK).

## Progress
- Read PAR-RED notes; counted failures over the 19 PAR-RED full-run logs + cifix log (inventory below).
- Built the lib test binary once: `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/LOAD-TIME/target run-heavy.sh cargo test -p vr-ide --lib --locked --no-run` (12m52s). Binary symlinked at `$TEAM_WS/qa-artifacts/LOAD-TIME/vr_ide_test` (real path `target/debug/build/vr-ide/9712a9b613dc3a69/out/vr_ide-9712a9b613dc3a69`); run it from `crates/vr-ide` through run-heavy.
- Started a baseline filtered run `vr_ide_test remote_` -> `qa-artifacts/LOAD-TIME/base_remote.log` (queued behind LEGACY-FORK's cargo in the heavy slot).
- No file changed yet (handover point if needed: everything below is analysis).

## Failure inventory (count over PAR-RED logs) and groups
| Group | Tests (fails) | Root cause | Kind | Planned fix |
|---|---|---|---|---|
| A1 place jobs late | remote_explorer operations_change… (18), new_file_on_a_disconnected… (9), delete_asks… (7), dialog_place_is_fixed… (6); slash rename_of_a_server_file… (1), same_path_decoys::rename_server_file… (1); remote_search opening_a_hit… (4) | `place_jobs::run_on` waits `JOB_WAIT` 300 ms (place_jobs.rs:43,257); a later answer goes to `place_jobs::drain` (from `App::tick`). These tests assert right after the command; `remote_explorer_tests::wait_for` only calls `drain_fs_events`, never `place_jobs::drain`, so a late open (new_file test, :825) is never applied in 10 s. Messages: "File operation on devbox: waiting for the server…", "no row …/b.txt" (rename went late), slash :1698 tab path not yet renamed | test (product follows its documented late path) | Reuse the `quiet(app)` pattern of `remote_file_tests.rs:194` (settle until `place_jobs::pending == 0` or a dialog is open, ticking): call after each submit/paste/delete/open; `wait_for` also runs `place_jobs::drain`. Slash /rename: drain is held while the palette is open (place_jobs.rs:286), so after Enter, if `pending>0`, Esc + settle, then the same assertions (late error comes as an error notice by design, explorer.rs:2509) |
| A1b stale waiting notice | remote_file link_prompt_in_vietnamese_at_80x24 (6, snapshot) | snapshot diff: extra row "Mở <tmp>/ws/k: đang chờ máy chủ…" — the `rfile.waiting` info notice (place_jobs.rs:264) stays for its 5 s TTL after its job was applied; test comment (remote_file_tests.rs:1361) expects the line to go with the job | product defect (stale "waiting for the server" after the answer is shown) | `PlaceJob` keeps its waiting notice text; removed from `app.notices` when the job leaves the list (applied / failed / cleared). Red test: force a late job, apply it, assert no waiting notice |
| A3 server Add Folder late path | remote_connect_ws added_notice_shows_server_names_safely (5), add_nested_server_folder_is_refused… (2) | (1) `add_server_root` names its job with the raw server path (app_workspace.rs:307 `path.display()`), so the late "waiting for the file system" notice shows U+202E unsanitized (SEC-R10) — log: `"Add Folder /home/bob/ev\u{202e}il: waiting for the file system…"`; (2) `drain_ws_job` reports a late server-add error as `ws.error` "workspace: …" (app_workspace.rs:253) while the in-time path says `ws.add_folder_error` "Add Folder: …" (:157) / `ws.add_failed` for Open (:163) | 2 product defects | sanitize the job name in `add_server_root`; in `drain_ws_job` use add_folder_error / add_failed (error level) for `server: Some((_, replace))`. Red: copies of both tests with `w.app.ws_job_wait = Duration::ZERO`; existing tests get `ws_job_wait = 30 s` (deterministic in-time path) |
| A2 explorer root/listing late | remote_explorer marks_a_missing_root… (7), empty_root_check_never_waits… (6, :661 wait 10 s), a_written_server_file… (2), rereads_a_late_listing… (1), change_on_the_server_shows_within_two_seconds (1, 2.41 s) | suspected: `Explorer::list` (commands/explorer.rs:497-560) skips the by-name root check when the listing was late, and `empty_root` (ROOT_CHECK_WAIT 300 ms) drops a late `browse` answer as "still there" with no later re-read (comment: "the next re-read asks again", but nothing triggers one) -> missing mark lost on a link slower than 300 ms. empty_root/written-file: not yet analysed (maybe lost announcement) | suspected product (lost update) | not started; candidate for split |
| B close order | remote_lifecycle close_hangs_up_the_login_after_the_helper_and_the_master (16, :1050 left [(true,false)]), disconnect_one_of_two_hosts_leaves_other (9, :762 left Connected), remote_forget forget_live_place_disconnects_first… (6, "helper had ended when its removal ran: Some(Connected)") | `remote/mod.rs::end_later` runs `bounded(remote.shutdown(true))` with `CLOSE_WAIT` 2 s (mod.rs:1040-1050); when the helper's Shutdown takes > 2 s the worker goes on to uninstall / `backend.close` / login hang-up while the Remote is not Closed. Suspected why Shutdown is slow: helper `procs::cleanup` ladder (vr-server procs.rs:270: HUP, wait 1 s, TERM+CONT, wait 4 s, KILL) — a server PTY shell still between fork and setsid is filtered out of the HUP pass (members(): `p.session != my_sid`, the in-process helper shares the test's session), an interactive shell ignores TERM, so only KILL at ~5 s ends it. NOT yet measured | to measure (timing eprintln in a copy of mod.rs end_later + procs ladder) | decide after measurement |
| C remote git | remote_git hostile_blame… (9), branch_and_ahead_behind… (7), gutter_and_blame… (4), git_scopes_to_active_place (2), same_path_two_places… (2), parent_repo_label… (1) — all `git_tests.rs:175 timed out waiting for …` after 15 s of ticking | suspected: a discovery or read that fails under load is treated as "no repo / nothing" (git.rs:996 "Other errors (a refused repo, a timeout) mean no repo") with no retry until the next change -> lost update. Not yet measured (need the GitError seen) | to measure | — |
| syntax | a_frame_cut_by_the_query_budget… (7, :481 "an uncut frame asks for nothing"), a_landed_parse_asks… (1, "notify did not fire") | frame-cut: the default query budget is exceeded under load, so the "uncut" frames are cut; test should set `set_query_timeout(WAIT)` before `draw_settled` (oracle unchanged). landed-parse: vr-syntax highlighter.rs:~593 `publish` (condvar notify) runs before `notify()` sets the wake flag, so `wait` can return before the flag; product order is right (wake after spans are visible); test must wait bounded for `take_wake` | test | as said |
| explorer drop_nested (8) | explorer_tests.rs:1229 ratio 11.9-32.7x (small 30-68 ms) | already CPU time; inflation under load from kernel time (page faults / mmap lock in a 32-thread process) counted in schedstat; algorithm is O(n log n) (explorer.rs:3070) | test measurement | candidate: count work or user-only time; split |
| docker hostile (6) | docker.rs:2272 21-29 s vs 20 s for the 5000-row scan | not analysed | — | split |
| cleanup (3) | a_child_past_the_deadline… (2: TERM at 300 ms before `sh` ran `trap '' TERM`), a_real_200k_tree… (1, 2.53 s) | deadline test: race in test setup; fix by making the child ignore TERM from exec (pre_exec SIG_IGN) keeping `took >= TERM_GRACE` | test | split if no time |
| terminal remote close-tab (4) | commands/terminal/remote.rs:569 "the copy outlived its tab" | not analysed | — | split |
| shim wall-limit (2) | supervise/shim.rs:564 proc_stat None | not analysed | — | split |
| ssh_tests sec_s16 / sec_s14 (1 each) | ssh_tests.rs:168 waiting for full screen | not analysed | — | split |
| legacy (4) | LEGACY-FORK's | — | — | not mine |

## HANDOVER state (context limit, COST-16)
unverified: tree not compiled since the first edits below (nothing built after them).

Working tree of `.worktrees/load-time` right now (`git diff --stat`):
- TEMPORARY, must be undone with `cp` from `$TEAM_WS/qa-artifacts/LOAD-TIME/*.orig` and `cmp`-checked before hand-back (BASE-51):
  - `crates/vr-ide/src/git.rs` (copy `git.rs.orig`): eprintln `LOADTIME discover failed: {e}` (line ~1002) and `LOADTIME git read failed: {e}` (~1571) — to learn which GitError hides the branch/marks in group C.
  - `crates/vr-ide/src/remote/mod.rs` (copy `remote_mod.rs.orig`): in `end_later`, timing of `remote.shutdown(true)` (`LOADTIME shutdown took …`, `LOADTIME after bounded shutdown … state …`) — group B.
  - `crates/vr-server/src/procs.rs` (copy `procs.rs.orig`): `ladder` phase prints (`LOADTIME ladder HUP ok/left [(pid,ppid,session,state,comm)]`, `TERM ok`, `KILL`) — group B hypothesis (a PTY child not yet in its own session escapes the HUP pass; an interactive shell ignores TERM; KILL at ~5 s > CLOSE_WAIT 2 s).
  - `crates/vr-ide/src/place_jobs.rs` (copy `place_jobs.rs.orig`): red-proof mutation `JOB_WAIT` = 0 ms (forces every place job onto the late path).
  - `crates/vr-ide/src/remote_explorer_tests.rs`: currently the ORIGINAL (HEAD) version, restored on purpose for the red run under the JOB_WAIT=0 mutation. The fixed version is saved at `$TEAM_WS/qa-artifacts/LOAD-TIME/remote_explorer_tests.rs.new` (wait_for also runs `place_jobs::drain`; new `quiet(app)` = wait until `place_jobs::pending == 0` or a dialog, 20 s; `submit` ends with `quiet`; `quiet` after both pastes and after the confirmed delete). Copy it back after the red run.
- PERMANENT (keep):
  - `crates/vr-ide/src/remote_file_tests.rs`: new test `remote_file_waiting_notice_goes_with_its_applied_job` (cut link, open, waiting notice shown, heal, settle, the notice must be gone) — red until the A1b product fix.

## Next steps for the next developer
1. Add the A3 red tests in `remote_connect_ws_tests.rs`: late variants of `remote_connect_ws_added_notice_shows_server_names_safely` and `remote_connect_ws_add_nested_server_folder_is_refused_with_one_notice` with `w.app.ws_job_wait = Duration::ZERO` (set before `add_via_picker`); give the two existing tests `w.app.ws_job_wait = Duration::from_secs(30)` so they test the in-time path deterministically.
2. Build 1 (red + measurement): `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/LOAD-TIME/target run-heavy.sh cargo test -p vr-ide --lib --locked --no-run`, then from `crates/vr-ide` run through run-heavy the new test binary (path printed by cargo: `target/debug/build/vr-ide/<hash>/out/vr_ide-<hash>` or `target/debug/deps`) with filters `remote_explorer_tests remote_file_tests remote_connect_ws_tests slash_tests remote_lifecycle_tests remote_forget_tests remote_git_tests --nocapture 2>&1 | grep -E "LOADTIME|FAILED|panicked|test result"`. Expect: old remote_explorer tests red with "waiting for the server" (JOB_WAIT=0), the new remote_file + connect_ws tests red; collect LOADTIME lines for B and C. The earlier baseline `base_remote.log` run (background task `bnwab8u9c`, queued in the heavy slot) uses the unmodified binary.
3. Restore `remote_explorer_tests.rs.new`; slash tests: after `/rename` Enter, if `place_jobs::pending > 0` (late; drain is held while the palette is open, place_jobs.rs:286), press Esc and settle, then the same assertions (late error = error notice by design, explorer.rs:2509). Build 2 with the mutation still in: fixed tests must be green under JOB_WAIT=0.
4. Product fixes (test-first, reds above): A1b remove a job's `rfile.waiting` notice when the job leaves `place_jobs` (applied in `drain`, failed, `clear`); A3 sanitize the job name in `App::add_server_root` (app_workspace.rs:307) and in `drain_ws_job` use `ws.add_folder_error` (`replace == false`) / `ws.add_failed` (`replace == true`) at error level for `server: Some(..)` (app_workspace.rs:245-253).
5. Decide B and C from the LOADTIME lines; then syntax tests (set `app.syntax.set_query_timeout(WAIT)` before the first `draw_settled` in `a_frame_cut_by_the_query_budget_asks_for_one_follow_up`; bounded wait for `take_wake` in `a_landed_parse_asks_the_event_loop_to_redraw`).
6. Restore every `.orig` (cp + cmp), final build, 3 full `cargo test -p vr-ide --lib --locked` runs, rustfmt --check on changed files, clippy. Remaining groups (A2, drop_nested, docker, cleanup, terminal remote, shim, ssh_tests) -> proposed split with the evidence in the table.

## Plan / order
1. A1 + A1b + A3 (most failures, causes known). 2. measure B, C. 3. syntax (cheap). 4. rest -> proposed split with the evidence above.

## Round 0, second developer (continued from the hand-over)
### Progress
- Restored the B/C measurement edits without running them (B, C out of scope; the prints were never compiled): `git.rs`, `remote/mod.rs`, `vr-server/src/procs.rs` back from `*.orig`, `cmp` clean.
- A1b product fix written (`place_jobs.rs`: a job keeps the text of its waiting / queued notice; `forget_notice` drops it when the job leaves the list: applied or failed in `drain`, or dropped by the new `place_jobs::clear(app)` used by `switch_workspace`). Test: `remote_file_waiting_notice_goes_with_its_applied_job` (predecessor's) + two assertions at the end of `remote_file_two_saves_of_one_file_run_in_order_without_a_false_conflict` (queued and waiting lines gone after both saves were applied).
- A3 product fix written (`app_workspace.rs`: `add_server_root` names its job with the sanitized server path; `drain_ws_job` reports a late server Add Folder / Open refusal as `ws.add_folder_error` / `ws.add_failed` at error level, like the in-time path). Tests: the two existing tests became helpers with a `wait` argument, run in time (`ws_job_wait` 30 s) and late (`Duration::ZERO`): `remote_connect_ws_late_nested_server_folder_is_refused_with_the_same_notice`, `remote_connect_ws_late_added_notice_shows_server_names_safely`.
- Slash `/rename` tests: `settle_place_jobs` (tick until `place_jobs::pending == 0`, 20 s); late path: the window closed (Ok(None)) and the refusal comes as an error notice (explorer.rs `rename_in_at`, by design); in time: the palette error as before. Decoy test: settle, then the same assertions plus "no error notice".
- Syntax tests: frame-cut test sets `set_query_timeout(WAIT)` before the first draw (uncut frames never cut by load; the cut ones still use ZERO); landed-parse waits (bounded 20 s) for the wake flag the worker sets right after `publish` (highlighter.rs:594-596 publish then notify).
- remote_search `opening_a_hit_selects_the_real_match…`: failure is `left: ""` (no selection) — search.rs:1174 "The server's answer is on its way: its tab comes then, without a selection" is a documented product choice; selecting the match when a late open lands is a product decision -> not changed here (see split).
- Red build state (experiment, copies in `qa-artifacts/LOAD-TIME/`): product + slash/syntax/explorer tests at HEAD (`*.head`), fixed versions in `*.fixed`; mutations `JOB_WAIT = 0` (place_jobs.rs), vr-syntax highlighter.rs default `query_timeout` ZERO and a 100 ms sleep between `publish` and `notify` (copy `highlighter.rs.orig`).
- Red run `qa-artifacts/LOAD-TIME/red1.log` (filtered, 32 threads, mutations in, tests/product at HEAD except the new tests): `77 passed; 14 failed`:
  - remote_explorer (HEAD tests, JOB_WAIT=0): delete_asks… :419 "File operation on devbox: waiting for the server…"; operations_change… :333 same; dialog_place_is_fixed… :786 NotFound (renamed file not there yet); new_file_on_a_disconnected… :825 wait_for 10 s never applied the late open; marks_a_missing_root_from_the_server_answer :485 (A2 test, red too under JOB_WAIT=0).
  - A3: late_nested… :176 left `["workspace: /home/bob/proj/src is inside …"]` right `["Add Folder: …"]`; late_added_notice… :369 `"Add Folder /home/bob/ev\u{202e}il: waiting for the file system…"` (raw U+202E, SEC-R10).
  - A1b: waiting_notice_goes_with_its_applied_job :296 "Open …/a.txt: waiting for the server…" still shown after the tab opened; two_saves… :990 "Open …: waiting…", "Save …: waiting…", "Save …: waits for the earlier server call" all still shown after both saves were applied; link_prompt_in_vietnamese_at_80x24: insta diff = the stale row "Mở <tmp>/ws/k: đang chờ máy chủ…" (saved `red1_link_prompt_vi.snap.new`, moved out of the tree).
  - slash: rename_of_a_server_file… :1466 "the server has no local-only.txt" (palette closed, answer late); decoy rename :1689 NotFound (server rename not applied yet).
  - syntax: a_landed_parse… :447 "notify did not fire" (100 ms between publish and notify); a_frame_cut… :486 "the frame was not cut" (default budget ZERO cuts the "full" frame too).
- Green-under-mutation build started (fixed tests + product fixes, JOB_WAIT=0 and the highlighter mutations still in): `green_mut1.log`.
- Green under mutation `green_mut1.log` (fixed tests + product fixes, JOB_WAIT=0, highlighter budget ZERO + 100 ms publish->notify gap): `test result: ok. 91 passed; 0 failed` (same filter as red1; includes all 14 that were red, also `remote_explorer_marks_a_missing_root_from_the_server_answer`, which `wait_for` + `place_jobs::drain` fixes: its late listing is a place job, so that A2 test belongs to A1).
- Mutations undone: `place_jobs.rs` JOB_WAIT back to 300 (`cmp` = `place_jobs.rs.fixed`), `vr-syntax/src/highlighter.rs` `cp` from `highlighter.rs.orig`, `cmp` identical; `git status` shows no vr-syntax change. `rustfmt --edition 2024 --check` on the 7 changed files: clean.
- Doc link in `open_at_then` now points at the free fn [`clear`] (was `PlaceJobs::clear`, removed).
- Started final: 3 full `cargo test -p vr-ide --lib --locked` runs (full1..3.log) + clippy (clippy.log).

### Summary (round 0)
- Files changed (vs master 7a7be4b8): `crates/vr-ide/src/place_jobs.rs` (A1b product), `crates/vr-ide/src/app_workspace.rs` (A3 product + `place_jobs::clear`), `crates/vr-ide/src/remote_file_tests.rs`, `crates/vr-ide/src/remote_connect_ws_tests.rs`, `crates/vr-ide/src/remote_explorer_tests.rs`, `crates/vr-ide/src/slash_tests.rs`, `crates/vr-ide/src/syntax_tests.rs`. Nothing under `legacy/**`, nothing in vr-server or vr-syntax.
- Tests added: `remote_file_tests::remote_file_waiting_notice_goes_with_its_applied_job` (A1b), assertions in `remote_file_two_saves_of_one_file_run_in_order_without_a_false_conflict` (A1b, queued + waiting lines), `remote_connect_ws_tests::remote_connect_ws_late_nested_server_folder_is_refused_with_the_same_notice` and `remote_connect_ws_late_added_notice_shows_server_names_safely` (A3; the two in-time tests now pin `ws_job_wait` = 30 s).
- Test changes (oracles unchanged, each still asserts the same outcome, only after the async answer is applied):
  - `remote_explorer_tests`: `wait_for` also runs `place_jobs::drain` (as `App::tick` does); `quiet(app)` after submit / both pastes / the confirmed delete waits until `place_jobs::pending == 0` or a dialog is open (20 s). Catches still: a wrong server/decoy write, a lost operation, a refusal not shown, a job that never finishes (20 s assert).
  - `slash_tests`: `settle_place_jobs` (20 s) after `/rename` Enter; late path checks the window closed and an error notice; in-time path unchanged; decoy test also asserts no error notice (stronger).
  - `syntax_tests`: frame-cut test gives the uncut frames a 20 s query budget (the default 50 ms is a load-sensitive wall-clock budget, not what the test is about); still catches: a cut frame that asks no follow-up, a follow-up that loops, a key-driven cut frame without its own follow-up, a restored budget that still cuts. Landed-parse test waits up to 20 s for the wake flag; still catches a parse that never wakes the loop and a wake taken twice.
- No bound guarding a user-facing promise was raised: JOB_WAIT (300 ms) and CLOSE_WAIT are untouched; the waits added are upper bounds on test waiting for an async answer, with the oracle checked after it.

## Failure cases
- work checked before an async answer is applied: test `remote_explorer_tests::*` (quiet / wait_for+drain), `slash_tests::rename_of_a_server_file_renames_nothing_on_this_disk`, `slash_tests::same_path_decoys::rename_server_file_changes_no_disk_and_keeps_decoy_content`, `syntax_tests::a_landed_parse_asks_the_event_loop_to_redraw` — all proven under JOB_WAIT=0 / a 100 ms publish->notify gap.
- wall-clock bounds started before setup: `syntax_tests::a_frame_cut_by_the_query_budget_asks_for_one_follow_up` (the 50 ms query budget ran on a loaded CPU; now 20 s for the uncut frames). The other wall-clock cases (drop_nested ratio, docker 20 s, cleanup 200k, CLOSE_WAIT) are in the split below.
- notices not cleared with their job: test `remote_file_tests::remote_file_waiting_notice_goes_with_its_applied_job`, `remote_file_two_saves_…` (applied path), `remote_file_link_prompt_in_vietnamese_at_80x24` (snapshot, late path under load). Failed path (`drain` Err) and `clear` (workspace switch): same `forget_notice` call, covered by review only (n-a test: a worker that drops its sender needs a panicking job; a workspace switch with a pending server job is not reachable from the test fixtures without a second workspace).
- answers out of order / a second request: n-a here — job order is unchanged (FIFO per key, existing tests `remote_file_save_then_*` pass).
- SEC-R10 late path: test `remote_connect_ws_late_added_notice_shows_server_names_safely`.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| settle until place jobs applied | `grep -rn "fn quiet\|fn settle_jobs\|fn jobs_done" crates/vr-ide/src` | pattern of `remote_file_tests::quiet` reused for `remote_explorer_tests::quiet`; `slash_tests::settle_place_jobs` copies `remote_search_tests::jobs_done` (test-private helpers, one per module as the codebase does) |
| sanitize a server name | `ui::safe_text::sanitize` | reused |
| in-time error texts | `answer_folder_picker` keys `ws.add_folder_error` / `ws.add_failed` | reused, no new i18n key |

## Self-review
- `forget_notice` matches by exact text and Info level: two jobs with the same text each remove one line; a notice the user dismissed is simply not found. If the user dismissed job 1's line and job 2 has the same text, job 1 leaving removes job 2's line early (cosmetic, no data).
- The ws job's own "waiting for the file system; it is applied when it answers" line is not removed when the ws job lands (same defect class, its text already says it will be applied; not in the scope's failing tests) -> listed in the split.
- `drain_ws_job` error level for a late server refusal is now Error (was Warning), as the in-time path; LOCAL jobs keep `ws.error` as warning.

## Proposed split (not fixed here; one row per task)
| Proposed task | Tests (fails in PAR-RED logs) | Suspected cause | Evidence | Size |
|---|---|---|---|---|
| LT-SEARCH-SEL (needs-user-decision) | remote_search_tests::remote_search_opening_a_hit_selects_the_real_match_not_the_sanitized_width (4) | a server open later than JOB_WAIT lands without the match selected: `commands/search.rs:1174` "its tab comes then, without a selection" (documented choice) | failure `left: ""` at remote_search_tests.rs:301 after `jobs_done`; options: (a) select the match when the late open lands if that tab is still active and untouched (proposed default), (b) keep and let the test pin the in-time path only | S (product, `open_result` done closure) |
| LT-CLOSE (B) | remote_lifecycle close_hangs_up_the_login_after_the_helper_and_the_master (16), disconnect_one_of_two_hosts_leaves_other (9); remote_forget forget_live_place_disconnects_first… (6) | `remote/mod.rs::end_later` goes on after `bounded(remote.shutdown(true))` hits CLOSE_WAIT 2 s; helper `procs::cleanup` ladder HUP 1 s -> TERM 4 s -> KILL; a PTY shell between fork and setsid may miss the HUP pass and ignore TERM, so only KILL at ~5 s ends it | predecessor's hypothesis, NOT measured (timing prints were written but never compiled; removed) | M (measure first) |
| LT-GIT (C) | remote_git hostile_blame… (9), branch_and_ahead_behind… (7), gutter_and_blame… (4), git_scopes_to_active_place (2), same_path_two_places… (2), parent_repo_label… (1) | `git.rs:~1002` discovery errors other than GitNotFound -> "no repo" with no retry; a read that fails under load is dropped until the next change (lost update) | all `git_tests.rs:175 timed out waiting for …` after 15 s; GitError not yet seen | M |
| LT-ROOT (A2 rest) | remote_explorer empty_root_check_never_waits… (6), a_written_server_file… (2), rereads_a_late_listing… (1), change_on_the_server_shows_within_two_seconds (1, 2.41 s) | `empty_root` (ROOT_CHECK_WAIT 300 ms) treats a late `browse` as "still there" with no re-read; a written-file announcement may be lost | `marks_a_missing_root…` turned out to be A1 (green with `wait_for`+drain); re-measure the rest on the new tests first | S-M |
| LT-WSNOTICE | (no failing test yet) | `run_ws_job`'s "waiting for the file system" line stays its 5 s after the ws job was applied (same class as A1b) | read in `app_workspace.rs` `drain_ws_job`; seen in red1 notices | S |
| LT-DROPNESTED | explorer_tests::drop_nested_keeps_order_and_scales (8) | CPU-time ratio inflated by kernel time under a 32-thread load (schedstat counts page faults / mmap lock) | ratio 11.9-32.7x, small case 30-68 ms (explorer_tests.rs:1229) | S (count work or user time) |
| LT-DOCKER | docker hostile 5000-row scan (6) | not analysed | docker.rs:2272 21-29 s vs 20 s | S-M |
| LT-CLEANUP | cleanup a_child_past_the_deadline… (2), a_real_200k_tree… (1) | deadline test: TERM at 300 ms before `sh` ran `trap '' TERM` (setup race; ignore TERM from exec); 200k: 2.53 s wall bound under load | cleanup logs | S |
| LT-TERMREMOTE | commands/terminal/remote.rs:569 close-tab (4) | not analysed ("the copy outlived its tab") | — | S-M |
| LT-SHIM | supervise::shim the_wall_limit_kills_grandchildren… (2) | `proc_stat(sleeper)` None at shim.rs:564 (grandchild not yet started or already reaped when read) | — | S |
| LT-SSH | ssh_tests sec_s16 / sec_s14 (1 each) | ssh_tests.rs:168 "waiting for full screen" (10 s wait under load) | — | S |

### Final runs, first set (full1..3.log, clippy.log)
- full1 `1829 passed; 11 failed`, full2 `1825 passed; 15 failed`, full3 `1826 passed; 14 failed`; clippy -D warnings: Finished, exit 0.
- MINE, all 3 runs: `i18n_tests::every_english_entry_is_used` and `every_key_a_call_site_names_has_an_english_entry` -> "app_workspace.rs: line 264: the key is not a string literal" (my `self.tf(key, …)` in `drain_ws_job`). Fixed: one literal `tf` call per case (`Some(false)` add_folder_error, `Some(true)` add_failed, `None` ws.error). Rerunning three full runs + clippy (full4..6, clippy2).
- Every test fixed in scope passed in all 3 runs (none of remote_file_*, remote_connect_ws_*, slash rename, syntax, remote_explorer operations/delete/dialog/new_file in the failure lists).

### Final runs, second set (after the i18n fix; full4..6.log, clippy2.log) — the evidence
```
# cargo test -p vr-ide --lib --locked (full, 32 threads, via run-heavy), tree = final diff
full4: test result: FAILED. 1830 passed; 10 failed; 10 ignored  (207 s)
full5: test result: FAILED. 1831 passed; 9 failed; 10 ignored   (181 s)
full6: test result: FAILED. 1831 passed; 9 failed; 10 ignored   (180 s)
# cargo clippy -p vr-ide --all-targets --locked -- -D warnings: Finished, exit 0
# rustfmt --edition 2024 --check on the 7 changed files: clean
```
Every test fixed here passed in full4, full5 and full6 (and in full1..3): remote_explorer operations_change / new_file_on_a_disconnected / delete_asks / dialog_place_is_fixed, slash rename_of_a_server_file / same_path_decoys::rename_server_file, remote_file link_prompt_in_vietnamese_at_80x24 / waiting_notice_goes_with_its_applied_job / two_saves, remote_connect_ws added_notice (+late) / add_nested (+late), syntax a_frame_cut / a_landed_parse, i18n_tests (green again after the fix).

Remaining failures (not fixed here, by name; each maps to a split row):
- full4: legacy::tests::an_account_in_use_is_skipped_and_reported (LEGACY-FORK's); remote_explorer_change_on_the_server_shows_within_two_seconds (LT-ROOT); remote_forget forget_live_place_disconnects_first_and_removes_helper (LT-CLOSE); remote_git gutter_and_blame / hostile_blame / branch_and_ahead_behind / same_path_two_places (LT-GIT); remote_lifecycle close_hangs_up_the_login… (LT-CLOSE); docker hostile_and_malformed_output_is_handled_safely (LT-DOCKER); cleanup::tests::a_real_200k_tree_with_a_2_s_box_returns_within_2_3_s (LT-CLEANUP).
- full5: legacy::tests::a_live_process_working_in_a_snapshot_keeps_everything (LEGACY-FORK's); remote_explorer empty_root_check_never_waits_on_a_hung_link, marks_a_missing_root_from_the_server_answer (LT-ROOT); remote_git hostile_blame / gutter_and_blame / branch_and_ahead_behind (LT-GIT); close_hangs_up… (LT-CLOSE); docker hostile (LT-DOCKER); slash_tests::ws_save_refuses_a_workspace_file_changed_since_it_was_opened (LT-WSJOB).
- full6: marks_a_missing_root… (LT-ROOT); explorer_tests::drop_nested_keeps_order_and_scales (LT-DROPNESTED); docker hostile (LT-DOCKER); forget_live_place… (LT-CLOSE); remote_git gutter / hostile / branch (LT-GIT); close_hangs_up… (LT-CLOSE); remote_search opening_a_hit_selects… (LT-SEARCH-SEL).
- Also seen in full1..3: remote_lifecycle disconnect_one_of_two_hosts_leaves_other, a_hung_master_and_supervisor_do_not_hold_the_close (LT-CLOSE); remote_git unlinked_place_runs_no_git_in_the_decoy, git_scopes_to_active_place (LT-GIT); remote_explorer a_written_server_file_gets_its_row_in_the_section (LT-ROOT); cleanup a_child_past_the_deadline… (LT-CLEANUP); slash ws_add_adds_a_folder_and_refuses_bad_ones (:683 left 1 right 2), ws_open_a_folder_asks_about_unsaved_files_first (:947 "Open Workspace …: waiting for the file system") (LT-WSJOB).

Split additions from these runs:
| Proposed task | Tests | Suspected cause | Evidence | Size |
|---|---|---|---|---|
| LT-WSJOB | slash_tests ws_add_adds_a_folder_and_refuses_bad_ones, ws_open_a_folder_asks_about_unsaved_files_first, ws_save_refuses_a_workspace_file_changed_since_it_was_opened | the LOCAL workspace job (`run_ws_job`, `ws_job_wait` 300 ms) answers late under load; the tests assert right after Enter without `drain_ws_job` (the A1 shape for ws jobs) | full3 :683 roots 1 vs 2, :947 notice "waiting for the file system"; full5 :1176 | S (test settle via `drain_ws_job`, + LT-WSNOTICE) |
| LT-ROOT (update) | `marks_a_missing_root…` still red under load (full2,3,5,6 at :504) though green under JOB_WAIT=0 | so it is not only a late place job: the late root check (ROOT_CHECK_WAIT 300 ms) path, as the hand-over suspected | — | S-M |

- Nothing left running from this task (the active cargo in the heavy slot is LEGACY-FORK's, cwd `.worktrees/legacy-fork`). Temporary files restored and `cmp`-identical: `git.rs`, `remote/mod.rs`, `vr-server/src/procs.rs`, `vr-syntax/src/highlighter.rs`; `place_jobs.rs` JOB_WAIT = 300 (cmp = `place_jobs.rs.fixed`). `git status`: only the 7 files above, nothing untracked.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | 7 files, 179+/20-: 2 product fixes (A1b, A3) for proven defects + tests of the scoped groups; B, C and the rest only written up |
| BASE-3 | pass | red1.log: 14 red for the named reasons (mutations / HEAD product); green_mut1.log 91/91 under the same mutations; full4..6 green for every fixed test |
| BASE-6 | pass | comments say what the code does |
| BASE-14 | pass | builds and runs as background tasks, no polling |
| BASE-16 | pass | Reuse table: quiet / jobs_done patterns, sanitize, existing i18n keys |
| BASE-19 | pass | notes continued from the hand-over, progress per step |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | n-a | the guard is the leader's gate; the brief asked for rustfmt on changed files + clippy -p vr-ide, both clean |
| BASE-38 | pass | rustfmt only on the 7 changed files |
| BASE-51 | pass | every experiment from a copy in qa-artifacts/LOAD-TIME and undone with cp; cmp identical (git.rs, remote/mod.rs, procs.rs, highlighter.rs, place_jobs.rs vs .fixed) |
| BASE-54 | pass | builds, logs, copies only in $TEAM_WS/qa-artifacts/LOAD-TIME |
| COST-1 | pass | every cargo command through run-heavy.sh, one at a time |
| COST-5 | pass | nothing of this task left running |
| COST-8 | pass | logs read by grep of failure lines only |
| COST-26 | pass | filtered red/green runs; full `--lib` only as the brief asked (3 + 3 after the i18n fix) |
| COST-31 | pass | ## Failure cases filled |
| SEC-R10 | pass | late Add Folder waiting notice now sanitized; test remote_connect_ws_late_added_notice_shows_server_names_safely |
| USER-20 | pass | USER-20 "Rust builds never run in parallel; one cargo process at a time through run-heavy (heavy_slots 1); nothing broader than `cargo test -p vr-ide --lib` (plus `-p vr-server` tests if you change vr-server).": only `-p vr-ide --lib` tests and clippy -p vr-ide, through run-heavy |
| USER-21 | pass | USER-21 "README, docs, code comments, tests, test data, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company; neutral placeholders only.": only placeholders (devbox, bob@h, /home/bob) |

notes-table check: `ok` for every BASE/COST row; the USER-20 and USER-21 rows quote the rule text as the brief gave it, but the checker wants the wording of user-rules.md, which this developer could not read (access denied) — leader to paste the exact quotes.

DONE LOAD-TIME

## Paused
- 00:33 review APPROVED (review_LOAD-TIME.md, 3 minor). QC (sonnet) paused: read diff + tests (A1b, A3 'Add Folder:', SEC-R10 U+202E assertions present); qc/qc.sh (2 full + 5 remote_ loops, d861ddc1) started and stopped, no verdict. QC noted: notes say marks_a_missing_root_from_the_server_answer still red in full5/full6 though AC-1 lists it — the resumed qc must settle it. Next: fresh qc reruns qc/qc.sh (PATH=$HOME/.cargo/bin:$PATH) → verdict; then quick pass (sonnet) for the 3 review minors, reviewer re-check, merge.

## Quick pass (review minors)
1. `crates/vr-ide/src/slash_tests.rs`: `/rename` test clears notices first; the late branch needs an Error notice whose text contains `local-only.txt`.
2. `crates/vr-ide/src/remote_connect_ws_tests.rs`: when the wait is zero, each `add_via_picker` in the nested-folder and server-names helpers is followed by `assert!(w.app.ws_job.is_some())` (three places).
3. `crates/vr-ide/src/remote_file_tests.rs` (where the place_jobs tests live): `remote_file_workspace_switch_drops_the_waiting_notice` (clear path) and `remote_file_a_worker_that_ends_drops_the_waiting_notice` (Err path, via `place_jobs::run_paths` on the SSH place with a worker that sleeps past JOB_WAIT and panics).
Product code unchanged.

Red proof (mutation on a copy of place_jobs.rs, restored, cmp OK): without `forget_notice` in `clear`, the switch test fails and the worker test passes; without it in the Err arm, the worker test fails and the switch test passes. Both green with the code.
Tests: `cargo test -p vr-ide --lib -- rename_of_a_server_file remote_connect_ws_ remote_file_workspace_switch remote_file_a_worker_that`, 3 runs, each 19 passed, 0 failed. Guard (fmt --check + clippy -D warnings) clean.
Not committed: the BASE-24 guard denied `git add`; the changes are in the worktree for the leader to stage.

## Rule compliance
| Rule | Status |
|---|---|
| BASE (all) | pass |
| COST (all; COST-26 related tests only) | pass |
| USER-20 (every cargo command through run-heavy) | pass |
| USER-21 (neutral names) | pass |
| Oracles not loosened | pass (only strengthened) |
Counts: pass 5, n-a 0. Nothing left running.
