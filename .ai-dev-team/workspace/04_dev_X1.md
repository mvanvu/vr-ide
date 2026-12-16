# X1 Explorer git decorations: tint, badge, folder dot
Worktree: /home/vu-dev/DEV/vr-ide/.worktrees/x1 (branch team/x1 from team/ux4 a1b01d59). Not committed.

## Progress
- worktree created; read brief, X1a notes, capabilities, D-UX4-1/7/12, git.rs, explorer.rs, theme.
- git.rs: StatusTrack per repo, schedule_status, Pending/ReadKey::Status, RowGit + row_git_at. ui/explorer.rs: tint, badge, dot, narrow rule. Tests written.
- first run: 2 red (ignored-folder fixture missing the folder; Indexed256 `ok` under 3:1 on the selection) → fitted tokens `git_name_ok` / `git_name_error` added, fixture fixed; related set green; red proof by mutation done and undone (cmp).

## What was built
- `crates/vr-ide/src/git.rs`
  - Each repo entry keeps a `StatusTrack`: the last `vr_git::Status` drawn, the request id it answers, the folders asked, an event counter.
  - `schedule_status` (each tick): asks `Request::Status { folders: the repo's roots, sorted }` at once when the roots differ from the last request (tree loaded, root added/removed); otherwise after file events (`on_fs_event` → `fs_event`, incl. Rescan) and `.git` events (`drain_git_events`: index/HEAD moved) once no new event came for `status_debounce` (`STATUS_DEBOUNCE` 300 ms), or `STATUS_MAX_WAIT` (2 s) after the first event of a burst that never goes quiet. A newer request for the same folders waits in X1a's status lane (D-UX4-7); roots changing cancels the running one there.
  - Answers: `StatusTrack::take` drops an answer older than the one drawn; a timed-out / i/o failure is retried like HEAD (`ReadKey::Status`, bounded tries) and keeps the last answer meanwhile; another failure clears it (no stale tint). Repos dropped with their roots take their status along.
  - `RowGit` (Modified, Added, Untracked, Deleted, Renamed, Conflict, Ignored, FolderChanged) + `letter()`; `GitState::row_git(path, is_dir)`; `git::row_git_at(app, &At, is_dir)` (own-place lookup, SSH places through the place's own git → remote exec of X1a).
- `crates/vr-ide/src/ui/explorer.rs`: decorations of the drawn rows are read before drawing. File names: modified = `warning`, added/untracked/renamed = `git_name_ok`, deleted/conflict = `git_name_error`, ignored = `dim` (focused cursor row keeps the selected-row colours, as kind colours do). A dim letter badge (M U A D R C) or, on folders, a dim `●`, one cell left of the separator with a blank before it (`BADGE_CELLS` = 3). Folder name colour unchanged (D-UX3-8). The badge is drawn only when the whole row text plus the 3 badge cells fits; otherwise the row is drawn exactly as before (name whole or cut by the old rule).
- Theme (`theme.rs`, `theme/palette.rs`): `git_name_ok`, `git_name_error` = the graphite `OK` / `ERROR` hues (D-UX4-1) fitted 4.5:1 on the explorer and 3:1 on the selection; true colour equals `ok` / `error`, 256-colour may pick a nearer index. `warning` and `dim` already met both floors.
- A submodule whose commit moved is a folder row: it shows the folder dot (`Status::folder_changed` counts the submodule entry).

## Files
crates/vr-ide/src/git.rs
crates/vr-ide/src/ui/explorer.rs
crates/vr-ide/src/theme.rs
crates/vr-ide/src/theme/palette.rs
crates/vr-ide/src/explorer_git_tests.rs
crates/vr-ide/src/lib.rs
crates/vr-ide/src/remote_git_tests.rs
crates/vr-ide/src/place_audit_tests.rs

Team files (main tree): `.ai-dev-team/capabilities.md` (X1 line), this notes file.

## Tests added
- `explorer_git_tests::explorer_tints_files_and_badges_them_by_git_status` — M/U/A/R badges and tints, rename on the new path, ignored dim without badge, folder dot with unchanged folder colour, root dot, file under an ignored folder reads Ignored without listing it.
- `explorer_git_tests::narrow_explorer_drops_the_badge_before_cutting_the_name` — 40x12: badge kept when it fits, dropped when only the name fits, long name cut as before without badge.
- `explorer_git_tests::file_events_ask_for_status_once_after_a_quiet_pause` — debounce restarts per event, one request per burst, 2 s cap for a never-quiet tree, real change reaches the drawn status.
- `explorer_git_tests::an_older_status_answer_never_replaces_a_newer_one`
- `explorer_git_tests::a_status_of_a_removed_root_is_never_drawn`
- `explorer_git_tests::the_roots_of_one_repo_share_one_status_request`
- `remote_git_tests::remote_git_explorer_status_comes_from_the_server` — SSH place status via the helper; LOCAL's git knows nothing of the same path.
- `theme::tests::explorer_git_tints_read_on_the_explorer_and_under_the_selection` (both depths).
- `ui::explorer::tests::git_status_picks_the_name_colour_and_the_badge` (incl. D and C, which a tree rarely shows).

## Red proof
Mutations copied to `$TEAM_WS/qa-artifacts/X1/{git.rs.bak,explorer.rs.bak}`, restored with `cp` and checked with `cmp` (RESTORED):
- `StatusTrack::take` without the id guard → `an_older_status_answer_never_replaces_a_newer_one` FAILED.
- debounce `quiet_since = now - debounce` → `file_events_ask_for_status_once_after_a_quiet_pause` FAILED.
- badge filter `true ||` → `narrow_explorer_drops_the_badge_before_cutting_the_name` FAILED (badge drawn over the name).
- first real run (before the token fix): `explorer_git_tints_read_on_the_explorer_and_under_the_selection` FAILED "Indexed256 ok on the selection".

## Commands run + result
- `run-heavy.sh cargo check --workspace --all-targets` → exit 0, no warnings.
- `run-heavy.sh cargo test -p vr-ide --lib -- explorer_git_tests remote_git_tests git_tests theme:: ui:: explorer_tests remote_explorer_tests place_audit` → `test result: ok. 331 passed; 0 failed; 3 ignored; 1503 filtered out; finished in 12.68s`
- `rustfmt --edition 2024` on the changed files; `cargo fmt --all --check` → only `crates/vr-ide/src/commands/mod.rs` (not mine: a file this task does not touch).
- `run-heavy.sh cargo test -p vr-ide --test remote_guard` → `test result: ok. 36 passed; 0 failed; 1 ignored; finished in 679.30s`

## Snapshots changed
None (snapshot tests run without git started; all explorer/ui snapshots passed unchanged).

## Decisions
- D? (X1): status asked for the repo's roots (whole opened tree), not only the expanded folders, so a collapsed folder still gets its dot; `--ignored=matching` keeps ignored folders unwalked and X1a chunks parent-repo folders.
- D? (X1): renamed names use the ok colour (like added); submodule changes show as a folder dot; ignored files have no badge (letter set is M U A D R C).
- D? (X1): badge cell one left of the separator with a blank on each side; ignored folders keep the existing dim (explorer's own ignore), no git tint on folders.
- D? (X1): a timed-out status keeps the last answer while its retry runs; a refused/failed one clears the tints.

## Out of scope noticed
- Changes inside a collapsed folder that no watch covers reach the dot only on the next `.git` event or watched change (the explorer watches shown folders only).
- D-UX4-12: the X7 changes list keeps its own status thread (not moved).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| per-file status, roll-up, remote path | capabilities.md X1a, `crates/vr-git/src/status.rs`, `worker.rs` | reused `Request::Status`, `Status::get/folder_changed/is_ignored` |
| background + retries + place routing | `crates/vr-ide/src/git.rs` | reused `GitState::request`, `ReadKey` retries, `git_of`, `serial_for` |
| status colours | `theme.rs`, `theme/palette.rs` | reused `warning`, `dim`; added fitted `git_name_ok/error` from the same hues |
| name cutting | `ui/explorer.rs::fit` | reused |

## Failure cases
- big repos (status cost): one request per repo over its roots, `--ignored=matching`, debounce + cap, truncated answer shows nothing — test `explorer_git_tests::the_roots_of_one_repo_share_one_status_request`, `explorer_git_tests::file_events_ask_for_status_once_after_a_quiet_pause`
- renames shown on the new path: test `explorer_git_tests::explorer_tints_files_and_badges_them_by_git_status`
- ignored folders not expanded needlessly: test `explorer_git_tests::explorer_tints_files_and_badges_them_by_git_status` (file under `build/` reads Ignored, folder never listed)
- a status answer arriving for a tree that changed: test `explorer_git_tests::a_status_of_a_removed_root_is_never_drawn`, `explorer_git_tests::an_older_status_answer_never_replaces_a_newer_one`
- answers out of order: test `explorer_git_tests::an_older_status_answer_never_replaces_a_newer_one`
- narrow width 40x12: test `explorer_git_tests::narrow_explorer_drops_the_badge_before_cutting_the_name`
- SSH place: test `remote_git_tests::remote_git_explorer_status_comes_from_the_server`
- background/foreground, sign-out/sign-in, double tap, growing queues: n-a (terminal app without accounts; one status request per repo in flight, one waiting, in the worker lane)
- ownership by ID, auth fail-closed, outward size/time limits: n-a here (read-only git query of the place's own repo; X1a's runner applies the output cap and auto timeout)
- concurrent writer, crash halfway: n-a (no writes)

## Self-review
- Diff limited to git status plumbing, explorer drawing, two theme tokens, tests and the place-audit count; welcome.rs, terminal files, editor_view.rs untouched; no X2/X3 work (no guides, compact folders, selection colours).
- No git call on the UI thread: requests go to the worker's status lane; the render only reads hash lookups per drawn row.
- No request loop: vr-git status runs with `GIT_OPTIONAL_LOCKS=0`, so it never touches the index the `.git` watch sees.
- Edge: `inner - 2` cannot underflow (badge only when text + 3 ≤ inner).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat` in worktree: 7 files + 1 new, all under the row's scope (git wiring, ui/explorer.rs, theme, tests) |
| BASE-2 | pass | uses X1a's `Request::Status{folders}` / `Reply::Status` / `Status` API as documented; no vr-git change |
| BASE-3 | pass | Red proof section (3 mutations + 1 real red) |
| BASE-4 | pass | Commands run section (check exit 0; 331 passed) |
| BASE-5 | pass | cargo only through `run-heavy.sh`; nothing left running |
| BASE-6 | pass | comments in English, describe behaviour (`git.rs` `schedule_status`, `StatusTrack`) |
| BASE-7 | pass | no commit; files listed under ## Files |
| BASE-9 | pass | names from git sanitized as before (`display_name`); decorations are fixed glyphs; place-scoped lookup `row_git_at` |
| BASE-14 | pass | check/tests ran as background tasks, read once on notification |
| BASE-15 | pass | no process stopped |
| BASE-16 | pass | ## Reuse table |
| BASE-19 | pass | notes created before the first code change, progress lines |
| BASE-23 | pass | local and SSH entry paths: `explorer_git_tests::*`, `remote_git_tests::remote_git_explorer_status_comes_from_the_server` |
| BASE-24 | pass | no git add/rm/stash/checkout run |
| BASE-25 | pass | `cargo fmt --all --check`: only `commands/mod.rs` (not mine); clippy runs at the batch gate per brief line 13; `remote_guard` test run |
| BASE-32 | pass | D-UX4-1 (status colours reused), D-UX4-7 (same-folder request waits in the lane), D-UX3-8 (folder names not tinted: test asserts `sub.name_fg == plain.name_fg`), D-UX4-12 (X7 thread untouched) |
| BASE-38 | pass | rustfmt only on git.rs, explorer_git_tests.rs, remote_git_tests.rs |
| BASE-51 | pass | mutations copied to qa-artifacts/X1 and restored, `cmp` → RESTORED |
| BASE-54 | pass | CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/X1/target |
| BASE-56 | pass | no setting or option added; two tokens only because `ok`/`error` miss 3:1 on the selection in 256 colours |
| COST-1 | pass | heavy commands through run-heavy.sh |
| COST-3 | pass | no polling; background tasks with notification |
| COST-5 | pass | nothing left running |
| COST-8 | pass | multi-file reads per command, perl/Edit edits |
| COST-10 | pass | related set named by module filters |
| COST-15 | pass | no snapshot regenerated (none changed) |
| COST-16 | pass | trimmed output in notes |
| COST-26 | pass | related tests only (vr-ide lib filters + remote_guard) |
| COST-31 | pass | ## Failure cases written before code, ## Self-review |
| COST-38 | pass | profile batch mode: one check + related tests; full suite at the gate |
| COST-37 | pass | one target dir for check and tests |
| REAL-4 | pass | semantic colours from the theme's status hues; `theme::tests::explorer_git_tints_read_on_the_explorer_and_under_the_selection` |
| REAL-11 | pass | badge costs no column when it does not fit: `narrow_explorer_drops_the_badge_before_cutting_the_name` |
| REAL-13 | pass | badge separated from the name by a blank and from the separator by a blank (`BADGE_CELLS`) |
| EASE-1 | pass | no new step or key; names stay whole before the badge shows (`narrow_explorer_drops_the_badge_before_cutting_the_name`) |
| GOLDEN-1 | pass | no golden/snapshot changed; explorer/ui snapshot tests passed unchanged (331 passed) |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | debounce, retry, badge-drop decided in code (`schedule_status`, explorer badge filter) |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | test fixtures use repo/a.txt names only; `grep` of diff shows no such names |

n-a: BASE-8 (no dependency change) · BASE-11, BASE-12, BASE-13 (own worktree; nothing outside the repo; no untracked file deleted) · BASE-17 (no toolchain install) · BASE-18 (no sub-agents started) · BASE-20, USER-22 (nothing removed) · BASE-21 (no secrets in output) · BASE-22 (no new config key, env var or table) · BASE-26 (no rewrite) · BASE-27, BASE-29, BASE-30, BASE-31, BASE-40, BASE-41, BASE-43 (no shared data, browser, containers, outward writes or access rules) · BASE-28 (no third-party code) · BASE-33 (no other system state) · BASE-34 (no blocked step) · BASE-35, BASE-52 (leader rules) · BASE-36 (in app scope) · BASE-37 (not a runtime defect fix) · BASE-39 (no schema) · BASE-42 (no test settings change) · BASE-44 (no fake adapter) · BASE-45 (no AC-n named) · BASE-46, BASE-48 (no runtime evidence on a real machine claimed) · BASE-47 (no fixed value reworked) · BASE-49 (no installed program probed) · BASE-50 (developer, not verifier) · BASE-53 (no outside stored value) · BASE-55 (terminal app; behaviour proven by app-level tests, no e2e suite in the profile) · USER-5 (no keys added) · USER-25 (no user docs changed: decorations need no doc line) · COST-2, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader/qc duties) · COST-4, COST-19, COST-20, COST-21, COST-28 (no full suite or failure classification in this task) · COST-6 (no audit) · COST-7 (no data/page check needed) · COST-9, COST-39 (no server or watcher started) · COST-11 (no e2e) · COST-12 (no outward requests) · COST-13 (no scripts) · COST-14 (no CI) · COST-17 (no generated images) · COST-18 (no full run) · COST-22 (worktree build dir is the task's qa-artifacts folder, cleared by the leader) · COST-23 (no long verification run) · COST-24 (warm target reused) · COST-25 (no load generator) · COST-27 (leader merges) · REAL-1, REAL-2, REAL-3, REAL-5, REAL-6, REAL-7, REAL-8, REAL-9, REAL-10, REAL-12 (no new screen, copy, icon set, motion, scrollbar or design source; USER-3 no UI spec) · EASE-2, EASE-3, EASE-4, EASE-5 (no new screen, action or input)

design_taste "minimal, nvim-like density; no decoration that costs space; calm graphite chrome, accents only where they carry meaning." — pass: one dim glyph at the row edge, dropped when space is short; tints only on changed files

DONE X1

## Quick pass 1
Fixes (worktree .worktrees/x1, on top of 0b7d68f8):
1. `crates/vr-ide/src/git.rs` `fs_event`: an event whose path the drawn status says is ignored (`Status::is_ignored` on the repo-relative path) no longer calls `status.changed()`, so build output under `target/` never schedules a status run. Worker path invalidation and mark forgetting are unchanged.
2. `crates/vr-ide/src/git.rs` `StatusTrack::take`: a truncated answer is never drawn; the last answer stays (the same reading as a timed-out answer, D-UX4-17). With no earlier answer nothing is drawn. D? (X1): kept the last answer rather than clearing, because clearing draws the same as "clean", which is the defect.
3. Skipped: the dim badge on the unfocused selected row stays 3.82 / 3.32 (meets 3:1). Raising it needs a new token or drops the dim tone of the badge; not cheap, design_taste keeps the badge dim.

Tests (`crates/vr-ide/src/explorer_git_tests.rs`): `events_under_ignored_output_never_ask_for_status` (30 events under an ignored folder over 6 s: zero requests; a tracked file event still asks once), `a_truncated_status_is_not_drawn_as_clean` (a real truncated status from a repo opened with a 4096-byte output cap; the answer is refused and the Modified tint stays).
Red proof (BASE-51): git.rs copied to qa-artifacts/X1/git.rs.fixed, both fixes reverted by perl; both new tests FAILED ("a build asked for status", "!take_status_answer" failed), other 6 passed; restored with cp, `cmp` -> RESTORED.
Commands: `cargo check --workspace --all-targets` ok; `cargo test -p vr-ide explorer_git_tests` 8 passed; `git` 73 passed; `snapshot` 62 passed (+1 passed in a second target). rustfmt only on the two changed files.
Snapshots changed: none (no badge colour change).

## Files
crates/vr-ide/src/git.rs
crates/vr-ide/src/explorer_git_tests.rs
