# S4b Bug: a tab's place after a server Save As
Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/s4b (team/s4b at 03061b9)

## Progress
- step 0: notes created; reading code
- step 1: red test remote_file_old_window_untitled_local_tab_saves_again_on_the_server_after_save_as added in crates/vr-ide/src/remote_file_tests.rs; running on master code
- step 1b: STOPPED before the first build. `df -B1 --output=avail /` = 19971416064 bytes (19.97 GB) < 20 GB limit of the brief; target-s4b does not exist yet and a test build takes ~6 GB (`du -sh .claude/worktrees/s6/target-s6` = 6.0G). Red run not done, no product code changed. Reported BLOCKED.

## State for the next agent
- Files changed: crates/vr-ide/src/remote_file_tests.rs (+42: test `remote_file_old_window_untitled_local_tab_saves_again_on_the_server_after_save_as`, after `remote_file_old_window_untitled_local_tab_saves_as_through_the_server`). Behaviour assertions (server file `n\nmore\n`, tab not modified, local snapshot unchanged incl. decoy `n.txt`) come before the place assertions, so a red run shows the real symptom first.
- Root cause (from reading, not yet proven by a run): place_jobs.rs `finish_save`, Save As branch (`if old.as_deref() != Some(target)`) sets `app.docs[i].path` but never `app.views[i].place`. `doc_place` (commands/file.rs:65) maps a LOCAL view to the window's place only while the doc has no file; once the path is set, the tab reads as LOCAL, so the next `save_doc` takes the local branch (`Document::save` on this disk).
- Proposed fix (smallest place): in that branch, next to `app.docs[i].path = Some(target.to_path_buf());`, set `if let Some(v) = app.views.get_mut(i) { v.place = place; }` (`place` = place_of(app, i) computed before the path is set = the place the bytes were written to).
- Next: `cargo test -p vr-ide --target-dir target-s4b remote_file_old_window_untitled_local_tab_saves_again` (through run-heavy.sh) once >= 20 GB free; record red; apply fix; related tests remote_file_tests, recovery, place, remote_guard; guard `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | n-a | no done claim; BLOCKED |
| BASE-14 | pass | no waiting loops; nothing started |
| BASE-15 | pass | no process started |
| BASE-19 | pass | this file, progress lines per step |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | not-run | guard not run (disk limit) |
| BASE-37 | not-run | red replay not run (disk limit) |
| BASE-38 | n-a | no formatter run |
| BASE-51 | n-a | no mutation made |
| BASE-54 | n-a | no done claim |
| COST-8 | pass | test added with Edit tool (a python heredoc was refused by the guard and not worked around) |
| USER-13, B5, SEC-S1/S2 | not-run | fix not made |
- step 1c: leader reports 26 GB free; running red in background
- step 2: red confirmed (qa-artifacts/S4b/red.txt: remote_file_tests.rs:1519 server left n\n, wanted n\nmore\n); fix applied in crates/vr-ide/src/place_jobs.rs finish_save Save As branch
- step 3: green + related tests + guard done (below). The table above (blocked round) is superseded by the final table below.

## Final (round 2)
- Files changed: crates/vr-ide/src/place_jobs.rs (+6: `finish_save` Save As branch sets `views[i].place = place`, the place the bytes were written to); crates/vr-ide/src/remote_file_tests.rs (+42: new test).
- Tests added: `remote_file_tests::remote_file_old_window_untitled_local_tab_saves_again_on_the_server_after_save_as`.
- Red (before fix, qa-artifacts/S4b/red.txt): `panicked at crates/vr-ide/src/remote_file_tests.rs:1519:5 left: [110, 10] right: [110, 10, 109, 111, 114, 101, 10]`. The plain Save after Save As never reached the server.
- Green (qa-artifacts/S4b/green.txt): both `remote_file_old_window_untitled_local_tab_*` ok; `2 passed; 0 failed`.
- Related (qa-artifacts/S4b/related_lib.txt): `cargo test -p vr-ide --lib -- remote_file_tests recovery place_tests place_audit_tests remote_lifecycle_tests` gives `162 passed; 0 failed`. `--test remote_guard` gives `11 passed; 0 failed`.
- Guard: `cargo fmt --all --check` exit 0; `cargo clippy --workspace --all-targets -- -D warnings` (with `--target-dir target-s4b`, D125) exit 0 `Finished`.
- `git diff | grep -nE '\|\| true|&& false'` is empty (exit 1). Nothing staged. target-s4b kept (D125).
- Deviations: none. Out of scope: none found.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| old remote window + LOCAL untitled tab fixture | remote_file_tests.rs | reused `window`, `local_untitled`, `settle`, `snapshot`, `append` |

## Rule compliance (final)
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | real red/green/related output in qa-artifacts/S4b/*.txt |
| BASE-14 | pass | long runs as background tasks, no wait loops |
| BASE-15 | pass | only my own cargo runs, all finished |
| BASE-19 | pass | progress lines above |
| BASE-24 | pass | `git status --short`: only 2 modified files + target-s4b/, nothing staged |
| BASE-25 | pass | fmt and clippy run as written, workspace-wide (only the target dir added) |
| BASE-37 | pass | red before the fix (red.txt) and green after (green.txt), same test |
| BASE-38 | pass | only `fmt --check` run, no auto-format |
| BASE-51 | n-a | no temporary mutation (red came from the master code itself) |
| BASE-54 | pass | diff limited to the 2 allowed files |
| COST-8 | pass | all edits with the Edit tool (an earlier python heredoc was refused by the guard and not worked around) |
| USER-13 | pass | vr-ide code decides the tab's place after Save As (from the job's own place); no model or user choice (row text corrected by the leader after monitor scan 9) |
| B5 | pass | `remote_file_old_window_untitled_local_tab_saves_as_through_the_server` still ok; the old window's first Save As is unchanged |
| SEC-S1 | pass | new test: local snapshot (decoy `n.txt`) unchanged after Save As + plain Save; the write goes only to the server |
| SEC-S2 | pass | place set from the job's own place (`place_of` before the path change), never from focus or a typed path |

## Merge check
Head e72d0de, target dir target-s4b. Logs in /tmp/s4b-logs/.
- cargo fmt --all --check: pass (fmt.log)
- cargo clippy --workspace --all-targets -D warnings: pass (clippy.log)
- cargo test -p vr-ide --lib: 2372 passed, 0 failed, 13 ignored (lib.log)
- cargo test -p vr-ide --test remote_guard: see guard.log (pass)
- Profile guard script = fmt + clippy: pass
Result: MERGE_OK

## Merge check 2
Head 8668177, target-s4b. Logs: .ai-dev-team/workspace/qa-artifacts/S4b/merge2/{fmt,clippy,lib,guard}.log
- fmt --check: pass
- clippy -D warnings: pass
- lib filtered (remote_file_tests place remote_git_tests git_tests recovery): 263 passed, 0 failed
- remote_guard: 11 passed, 0 failed
- df -h /home: 33G free
Result: MERGE_OK
