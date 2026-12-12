# GF-SAVEOWN save_as_to_own_path_never_loses_a_concurrent_write: held runs too
- Worktree: /home/rainy/vr-ide/.worktrees/saveown (branch team/saveown, base afbed9ba = GF-SAVERACE). Uncommitted;
  the leader commits.
- Files changed:
  - crates/vr-ide/src/commands/file.rs — test seam only: `#[cfg(test)] { seam::before_commit(); }` in `save_doc`
    right before `doc.save()`; the doc of `seam::on_next_commit` now names Save and what "the version to replace"
    is for it (the snapshot). `save_doc` does NOT call `seam::commit_error()`: `fail_next_commit` keeps its meaning.
  - crates/vr-ide/src/dialog_tests.rs —
    - `save_as_to_own_path_never_loses_a_concurrent_write` passes `held = true` (8 held runs per writer mode);
    - review finding 1: the `Place` comment no longer claims the n = 6 held runs race the commit (reworded, below);
    - review finding 2: the `Before` fallback is decided by `swept_refused` (the sweep's own refusals, taken before
      the held loop), not by `refused`, which held runs raise; a comment says why.
- Tests added: no new test fn. Held runs now also run in `save_as_to_own_path_never_loses_a_concurrent_write`.
- Deviations from the plan: one extra red run of the same mutant with the sweep emptied (test file temporarily
  mutated, restored by `cp`), to show the held runs catch the defect on their own (the GF-SAVERACE review's
  evidence caveat). Same mutant, so still the one mutation red proof; sequential through run-heavy.
- Out-of-scope issues noticed: none.

## Review findings of GF-SAVERACE (applied here)
1. dialog_tests.rs `Place` comment — fixed. New text: the held version "is complete before the save's own freshness
   check, so the save is refused there, before a temp file is written. With one version nothing else changes the
   file, so a save that replaces it always fails; with more, later versions keep changing the file while the
   refusal and the prompt shown again read it." This holds for Save too: `Document::save` → `save_to_own_path(true)`
   compares the stamp with the snapshot before `write_to` (vr-core document.rs `save_to_own_path`). The GF-SAVERACE
   notes' sentence "The n = 6 runs and the sweep still race it" is corrected here: only the sweep can race the
   window inside `write_atomic`; vr-core's hook tests pin it deterministically.
2. dialog_tests.rs fallback — fixed: `let (swept, swept_refused) = (raced, refused);` before the held loop and
   `if swept_refused == 0 { Before ... }`. A sweep with no refusal now runs `Before` again, as before GF-SAVERACE.

## Oracle argument (assertion changes, for the opus reviewer)
No assertion was removed, relaxed or reworded. Changes to what the test asserts:
- save_as_own gains, per writer mode, 8 held runs, each asserting `!ok` ("saved over a version created while Enter
  ran"), that the seam fired ("Enter never reached the commit seam") and that the version began inside Enter
  ("began outside Enter"), plus every check a sweep run gets (`assert_exchange_proofs_known`,
  `assert_no_lost_write_swapping`, `asks_again || told_of_copy`). Strictly more checks.
- `raced > 0` for save_as_own is now met by held runs whatever the load (the same reasoning the GF-SAVERACE
  reviewer accepted for the other three tests): the unsynchronised count stays printed as `sweep S`.
- The `Before` fallback now runs in strictly more cases than in afbed9ba (sweep refusals 0 → runs, whatever the
  held runs did), the same cases as before GF-SAVERACE. Nothing it caught is lost.
Defect classes and what catches them:
1. **Lost write on Save** (a version written after the document's snapshot and before the commit is replaced):
   held runs put that version in place inside Enter, at the commit point, every run. A save that ignores the
   snapshot succeeds and leaves ours over a version begun before Enter ended → `assert_no_lost_write_swapping`
   (testutil.rs:359) and `!ok`. Mutation `doc.save()` → `doc.save_overwrite()` in save_doc: red 4/4
   (mutation.log), and red 4/4 with the sweep emptied (mutation-held.log: the first held run panics at
   testutil.rs:359), so held runs catch it on their own, idle and beside 32 burners.
2. **Refusal not shown**: `asks_again` (`is_external(app, true)`) on every refused run; held runs give ≥ 8 refusals
   per mode through `save_doc` → `ChangedOnDisk` → `prompt_external_change`.
3. **Torn or mixed file**: oracle on every run, unchanged.
4. **Test silently not racing**: the held asserts fail loudly if the seam stops firing or moves out of Enter.
5. **Window inside `write_atomic`** (after the stamp check, before the commit): not covered deterministically at
   the App level (as in GF-SAVERACE); pinned in vr-core document.rs tests with hooks at BeforeRename / BeforeSwap.

## Seam safety
- Release / non-test builds: the call sits in a `#[cfg(test)]` block; `mod seam` is `#[cfg(test)]`. Non-test
  `save_doc` compiles exactly as before.
- No leak across tests: the hook lives in a `thread_local!` on the test thread, is taken before it runs (fires at
  most once), and is registered only in held runs after `prepare`. Unregistered → `before_commit()` is a no-op, so
  every other `save_doc` caller in tests (ctrl+s, close, quit, search_tests) is unchanged.
- No other held test is moved to this seam: none of the save_as_doc / Replace / Keep mine Enter paths calls
  `save_doc` before `injected_commit_error` (all save_doc callers checked, see Failure cases); green.log shows
  `held 8` with all asserts passing for those tests.

## Commands run + result (trimmed)
All through `$TEAM_BIN/run-heavy.sh`, sequential, target dir `$TEAM_WS/qa-artifacts/GF-SAVERACE/target`,
`CARGO_PROFILE_DEV_DEBUG=0`. Logs in `$TEAM_WS/qa-artifacts/GF-SAVEOWN/`.
- `rustfmt --edition 2024 --check crates/vr-ide/src/dialog_tests.rs crates/vr-ide/src/commands/file.rs` → ok.
- `cargo check -p vr-ide --all-targets` (final code) → exit 0, no warnings, `Finished dev profile ... in 4m 02s`
  (check.log).
- Green, final code: `TT=32 load-run.sh 3 64 dialog_tests` (green.log):
  - `test result: ok. 27 passed; 0 failed` in 6/6 runs (3 idle, 3 beside 64 burners); no FAILED / panicked;
  - 42 mode lines with `held 8` (7 per run: save_as_new ×1, replace ×2, keep_mine ×2, save_as_own ×2);
  - save_as_own idle: `ok=39 refused=9 raced=9 (sweep 1, held 8)`, …; with burners e.g.
    `InPlace: ok=29 refused=19 raced=22 (sweep 14, held 8)`, `TempRename: ok=37 refused=11 raced=11 (sweep 3, held 8)`.
- Mutation red (`doc.save()` → `doc.save_overwrite()` in save_doc; copy file.rs.fixed, restored by `cp`, `cmp` ok):
  - mutation.log, `load-run.sh 2 32 save_as_to_own_path_never_loses`: `test result: FAILED` 4/4 (panics at
    testutil.rs:359 ×3, :349 ×1).
  - mutation-held.log, same mutant plus the sweep emptied (`0..5 * STEPS` → `0..0 * STEPS`; copy
    dialog_tests.rs.fixed, restored by `cp`, `cmp` ok): `test result: FAILED` 4/4, panic at testutil.rs:359 within
    0.09–0.30 s, i.e. in the first held run (n = 1), before the After/Before fallbacks.
- `git diff --stat` after restore: file.rs 10 +++++++---, dialog_tests.rs 18 +++++++++++-------.

## Tests for the gate
- `dialog_tests::save_as_to_own_path_never_loses_a_concurrent_write` — its two lines must show `held 8`; held runs
  show a version written after the snapshot and before Save's commit is refused and the prompt opens.
- `dialog_tests::save_as_new_name_never_loses_a_concurrent_create`, `replace_…`, `keep_mine_…` — the fallback change
  (`swept_refused`); still `held 8`.
- `dialog_tests::save_as_to_own_path_checks_freshness_like_save` and every test that saves through ctrl+s — the new
  no-op seam call in save_doc.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| a hook at the Save commit | commands/file.rs `mod seam` (GF-SAVERACE) | reused `seam::before_commit()`; no new seam API |
| held runs for the own-path Save As | dialog_tests.rs `race_enter_on` `held` flag, `Place::Held(n)` | reused; only the caller flag flips to `true` |
| a load harness | qa-artifacts/GF-SAVERACE/load-run.sh | copied to qa-artifacts/GF-SAVEOWN/load-run.sh (worktree and log dir changed) |

## Failure cases
- Another writer between the check and the write on the own-path Save As (Enter → `save_doc` → `Document::save`)
  → test dialog_tests.rs::save_as_to_own_path_never_loses_a_concurrent_write (held runs). Mutation-proven above.
- Hooks leaking across parallel tests → by construction (thread_local, taken before it runs, registered after
  `prepare`); a hook that never fires fails the run at once ("Enter never reached the commit seam"). green.log
  runs 27 dialog tests on 32 threads, 6/6 green.
- The held writer landing before the seam point, so the run measures nothing → the writer starts inside the hook;
  each held run asserts the version began between `enter_at` and the end of Enter ("began outside Enter").
- The new `save_doc` seam firing a hook meant for another commit (Keep mine, Replace, Save As new name) → n-a:
  no such Enter path calls `save_doc` before `injected_commit_error` (save_doc callers: file.rs 54, 295, 343, 667,
  886; commands/app.rs 114; app_workspace.rs 750; remote/lifecycle.rs 701 — each its own command). Held runs of
  those tests would fail `!ok` or "began outside Enter" if one did; green.log shows them passing.
- `fail_next_commit` meaning changing for Save → n-a: save_doc calls only `before_commit()`.
- A crash halfway → n-a: no write path changes.

## Self-review
- The hook runs while `app.docs[i]` is mutably borrowed (`doc`); it captures only a path clone, the mode and an
  `Rc` slot, never `app`, so no borrow conflict (compiles; green).
- `swept_refused` is copied before the held loop, so held refusals cannot hide the `Before` fallback; `refused`
  still totals all runs for the printed line.
- Comments: English, no history wording; the `on_next_commit` doc matches the four callers now.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: only crates/vr-ide/src/dialog_tests.rs and crates/vr-ide/src/commands/file.rs (cfg(test) seam) |
| BASE-3 | pass | mutation.log FAILED 4/4; mutation-held.log FAILED 4/4 with the sweep emptied; green.log 6/6 on final code |
| BASE-4 | pass | `## Commands run + result`: check exit 0 no warnings; "27 passed; 0 failed" × 6; rustfmt --check ok |
| BASE-5 | pass | all cargo/test runs via run-heavy.sh; burners trap-stopped; background tasks exited 0 |
| BASE-6 | pass | English comments on the trap only (why held runs do not replace `Before`; what held versions race) |
| BASE-14 | pass | long runs as background tasks, resumed by notification; no sleep loops |
| BASE-16 | pass | `## Reuse` table |
| BASE-19 | pass | notes created before the first edit, progress logged per step |
| BASE-23 | pass | all four commit paths reachable by Enter in the race tests (save_as_doc, Replace, keep_mine, save_doc) now have held runs |
| BASE-32 | pass | D-CI-1 respected: the row exists so save_as_own cannot go red under load like save_as_new did |
| BASE-38 | pass | rustfmt only on the two task files |
| BASE-51 | pass | qa-artifacts/GF-SAVEOWN/*.orig, *.fixed; both mutations undone with `cp`; `cmp` identical (RESTORED) |
| BASE-54 | pass | logs, scripts, copies only in $TEAM_WS/qa-artifacts/GF-SAVEOWN/; shared warm target dir of GF-SAVERACE as the brief allowed; nothing removed |
| COST-1 | pass | heavy commands via run-heavy.sh |
| COST-5 | pass | nothing left running: burners stopped by the script trap, all background tasks exited |
| COST-8 | pass | edits batched per file; check + green in one task |
| COST-13 | pass | load-run.sh kept in qa-artifacts/GF-SAVEOWN/ |
| COST-16 | pass | full outputs in check.log, green.log, mutation.log, mutation-held.log; summaries here |
| COST-25 | pass | burners ≤ 64 only inside load-run.sh via run-heavy.sh, trap-stopped |
| COST-26 | pass | only dialog_tests (every user of the changed seam and helper) ran; no whole suite |
| COST-31 | pass | `## Failure cases` written before code; `## Self-review` |
| COST-37 | pass | one target dir (the warm GF-SAVERACE one) for every build |
| COST-38 | pass | `## Tests for the gate` |
| USER-20 "no parallel Rust builds; all cargo through run-heavy; one cargo check, related dialog_tests under load a few times plus one mutation red proof" | pass | one check; green 6 runs; one mutant (two red runs of it, the second isolating held runs, disclosed under Deviations); all sequential via run-heavy |
| USER-21 "no names of the user's other projects, customers, hosts, key files, accounts or company" | pass | diff and notes name none |

Project CLAUDE.md "no AI attribution anywhere": pass — no commit made; diff and notes carry none.

n-a: BASE-2 (no contract) · BASE-7, BASE-24 (no commit; the leader commits) · BASE-8 (no dependency change) · BASE-9 (no input boundary; test-only seam) · BASE-10 (merged into COST-26) · BASE-11 (own worktree; no stash/checkout/restore) · BASE-12 (no other repository) · BASE-13 (no untracked file deleted) · BASE-15 (no process stopped by hand) · BASE-17 (nothing installed) · BASE-18 (no sub-agents) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-22 (no new config/env names) · BASE-25 (guard and clippy deferred to the batch gate: USER-20, profile in the state folder) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (own code) · BASE-29, BASE-40, BASE-41 (no browser, outward write or credentials) · BASE-31 (no container) · BASE-33 (no other system) · BASE-34 (no denied step routed around; one python heredoc edit refused by the guard, redone with the Edit tool) · BASE-35, BASE-52 (leader) · BASE-36 (no app scope change) · BASE-37 (not a running-app defect) · BASE-39 (no schema) · BASE-42 (no runner setting changed) · BASE-43 (no access rule) · BASE-44, BASE-55 (no UI flow) · BASE-45 (no AC) · BASE-46 (no runtime evidence of the app) · BASE-47 (no shown value) · BASE-48 (no machine state reported) · BASE-49 (no program usage probed) · BASE-50 (not a verifier) · BASE-53 (no stored value)
n-a: COST-2, COST-6, COST-7, COST-19, COST-20, COST-21, COST-24 (no UI or qc work) · COST-3 (no polling) · COST-4, COST-9 (merged into COST-26 / COST-5) · COST-10 (related set: all dialog_tests) · COST-11 (no e2e) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader) · COST-14 (no CI wait) · COST-15, COST-17 (no goldens) · COST-18 (no full run) · COST-23 (no run over 30 min) · COST-28 (no flake rerun) · COST-30 (reviewer) · COST-39 (no leaked process)

Note after the runs: one comment in dialog_tests.rs (the `Before` fallback, lines ~737-739) was reworded after
green.log ("refused at the commit" → "puts its version in place only once Enter runs") so it does not repeat the
inaccuracy of review finding 1. Comment-only (diff against dialog_tests.rs.fixed is that comment alone); rustfmt
--check ok; no rebuild needed for it.
