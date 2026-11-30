# R8 vr-fs: WorkspaceFs, WatchSet, Seen, LocalFs, conformance suite, fence checks in vr-fs and vr-search (+ D46 safe_replace, D47 watch_dirs)
- Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-acac31ed0a7b0fd3f (branch worktree-agent-acac31ed0a7b0fd3f).
- Tools available: Bash, Read, Edit, Write, Skill, ToolSearch (deferred: TaskStop, Monitor, ...), Artifact, Agent (not used, BASE-18), SubagentHandback.

## Progress
- worktree HEAD was b90dac5 (no R3 fence, no R1 crates) although the brief says "from current master"; clean tree, so `git merge --ff-only master` → 353efd1 (fast-forward of my own isolated branch, no commit, nothing staged). Task base = 353efd1.
- (context lost: run stopped by the leader on ENOSPC, disk freed to 59 GB, resumed.) ENOSPC check: every changed/new file reviewed — git diff of all 9 modified files reads whole and as intended; the 5 new files (`crates/vr-fs/src/{place,conformance}.rs`, `crates/vr-fs/tests/{place,fence}.rs`, `crates/vr-search/tests/fence.rs`) end at a closing brace, no NUL bytes, `git diff --check` clean; all compile and pass. No half-written file found. `target/debug/incremental` removed to free space; builds run with `CARGO_INCREMENTAL=0`.
- Fixed clippy `cloned_ref_to_slice_refs` (4x `&[x.clone()]` → `std::slice::from_ref(&x)`) in the two new fence tests; rustfmt on the files of this task.
- Added R8 entries to `.ai-dev-team/capabilities.md` (vr-fs section).
- Leader gate (BASE-25 / §6): ran the workspace guard as written in the background → exit=0 (Guard section).
- Red check re-shown for the 5 fence helpers, each restored and confirmed byte-equal; stray `crates/vr-fs/rel.txt` from the first red run deleted; fence tests green again (Red check section).
- Rewrote `## Rule compliance`: every BASE-1..49 and COST-1..21 appears once (row or `n-a:` line).

## Files changed
- vr-core (D46/D47): `crates/vr-core/src/safe_replace.rs` (`fence_both` in `replace_if_unchanged`, `create_if_absent`, `exchange_files`, `rename_noreplace`), `crates/vr-core/src/watch.rs` (`watch_dirs` checks the canonical path while armed), `crates/vr-core/tests/fence.rs` (+3 tests).
- vr-fs: `crates/vr-fs/src/place.rs` (new: `WorkspaceFs`, `WatchSet`, `Seen`, `SaveHow`, `PlaceKind`, `LocalFs` + unit tests running the conformance suite), `crates/vr-fs/src/conformance.rs` (new, feature `test-util`), `crates/vr-fs/src/lib.rs`, `crates/vr-fs/src/ops.rs` (`fenced` on every op), `crates/vr-fs/src/tree.rs` (`fenced_dir` in `children`), `crates/vr-fs/src/file_index.rs` (root check), `crates/vr-fs/tests/place.rs`, `crates/vr-fs/tests/fence.rs` (new).
- vr-search: `crates/vr-search/src/project.rs` (`open_regular` + root check), `crates/vr-search/src/replace.rs` (path and resolved target), `crates/vr-search/tests/fence.rs` (new).

## Commands (real output, trimmed)
- `cargo test -p vr-fs` → lib 70 passed / 1 ignored (incl. place:: + conformance on LocalFs); `--test fence` 7 passed; `--test place` 5 passed; `racing_writer` 2 passed.
- `cargo test -p vr-search --test fence` → 6 passed; `cargo test -p vr-search --lib project::` → 12 passed / 1 ignored.
- `cargo test -p vr-core --test fence` → 13 passed; `--lib document::` 68 passed / 1 ignored; `--lib safe_replace` 15 passed; `--lib watch` 21 passed.
- `cargo clippy -p vr-core -p vr-fs -p vr-search --all-targets --features vr-fs/test-util -- -D warnings` → Finished, no warnings.
- `cargo fmt -p vr-core -p vr-fs -p vr-search --check` → clean.

## Reuse
| Need | Reused | Note |
|---|---|---|
| doc open/save/check | vr-core `Document` byte API (R3) | LocalFs delegates only |
| listing / ops / watch | `Tree`, `ops`, `vr_core::Watcher` | LocalFs delegates only |
| fence | `vr_core::fence` (R3) | `check`, `armed`, trap mode in tests |
| racing writer | `vr_core::testutil` | unchanged |

## Guard (BASE-25): the profile `guard` as written, whole workspace
- `$TEAM_BIN/run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'` (started 2026-11-28T13:31:09+07:00 on the final code; log `qa-artifacts/R8/guard.log`):
  `Finished dev profile [unoptimized + debuginfo] target(s) in 2m 01s` · `exit=0`; `rule-checks.sh guard-line` → `BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`
- Its only warnings are cargo manifest `unused dependency` warnings for vr-git, vr-ide, vr-proto, vr-remote, vr-server, vr-term (stub crates and deps from R1). They are not lints from this task's files, and this task changed no Cargo.toml. Out of scope.

## Red check (BASE-3)
The red runs from before the ENOSPC stop were lost along with the agent's context, so I re-showed them on the final code. Each fence helper was disabled in turn (early `return Ok(())`), its fence test was run, and the file was restored byte for byte (`qa-artifacts/R8/red.sh`; `cmp` confirmed each restore):
- vr-fs `ops::fenced` → `cargo test -p vr-fs --test fence`: FAILED, 2 passed / 5 failed (file_operations_refuse_decoy_paths, local_fs_refuses_decoy_paths, relative_and_parent_paths_are_refused, a_symlinked_folder_in_an_allowed_dir_cannot_lead_out, trap_mode_panics_on_a_file_operation)
- vr-fs `tree::fenced_dir` → FAILED, 3 passed / 4 failed (listing_and_index_refuse_decoy_paths, local_fs_refuses_decoy_paths, relative_and_parent_paths_are_refused, a_symlinked_folder_in_an_allowed_dir_cannot_lead_out)
- vr-search `project::fenced_dir` → `cargo test -p vr-search --test fence`: FAILED, 4 passed / 2 failed (project_search_refuses_decoy_roots, project_search_refuses_a_root_that_links_out)
- vr-core `safe_replace::fence_both` (D46) → `cargo test -p vr-core --test fence`: FAILED, 12 passed / 1 failed (safe_replace_write_functions_refuse_decoy_targets)
- vr-core `watch::fence_resolved` (D47) → FAILED, 11 passed / 2 failed (watch_dirs_refuses_a_symlink_in_an_allowed_dir_that_leads_out, watcher_entry_points_refuse_decoy_paths)
- After the restores: vr-fs fence 7 passed, vr-search fence 6 passed, vr-core fence 13 passed; `cargo fmt --all --check` clean. The first red run (fence disabled) created `crates/vr-fs/rel.txt` (0 bytes) through a relative path; I deleted it. The working tree status afterwards shows only the task's files.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-R6 | pass | conformance `watch_dir_reports_an_entry_made_elsewhere`, `watch_reports_a_file_changed_elsewhere` (`PATIENCE` = 2 s) on LocalFs, inside `cargo test -p vr-fs` lib: 70 passed |
| AC-R7 | pass | conformance `save_checked_refuses_a_change_made_elsewhere`, `overwrite_seen_replaces_only_the_version_shown`, `save_as_seen_refuses_a_target_changed_after_it_was_shown`, `own_save_is_not_reported` |
| AC-R17 | pass | `crates/vr-fs/tests/fence.rs` (7 passed), `crates/vr-search/tests/fence.rs` (6 passed): decoy snapshot unchanged, trap mode panics; Red check section |
| SEC-R8 | pass | fence in `crates/vr-fs/src/ops.rs` (`fenced`, every op), `crates/vr-fs/src/tree.rs` (`fenced_dir`), `crates/vr-fs/src/file_index.rs` (roots), `crates/vr-search/src/project.rs` (`open_regular`, roots), `crates/vr-search/src/replace.rs` (path and resolved target); symlink-out tests in each crate |
| D46 | pass | `crates/vr-core/src/safe_replace.rs` `fence_both` in the 4 public write functions; `safe_replace_write_functions_refuse_decoy_targets`, `safe_replace_keeps_working_inside_allowed_dirs` (vr-core fence: 13 passed) |
| D47 | pass | `crates/vr-core/src/watch.rs` `fence_resolved` (canonical path while armed); `watch_dirs_refuses_a_symlink_in_an_allowed_dir_that_leads_out` |
| BASE-1 | pass | diff = the R8 row's files, plus `safe_replace.rs`, `watch.rs`, `crates/vr-core/tests/fence.rs` (D46/D47) and `.ai-dev-team/capabilities.md`; out-of-scope manifest warnings only noted (Guard) |
| BASE-2 | pass | `WorkspaceFs` / `WatchSet` / `Seen` / `SaveHow` / `PlaceKind` as in the plan; `LocalFs` delegates only (`crates/vr-fs/src/place.rs`) |
| BASE-3 | pass | Red check section: 5 helpers disabled → the named tests fail; restored → green |
| BASE-4 | pass | Commands, Guard and Red check sections (trimmed real output) |
| BASE-5 | pass | guard and crate test runs went through run-heavy.sh; nothing left running |
| BASE-6 | pass | code, comments and notes in English; comments explain why (e.g. the `fenced` doc comment in `crates/vr-fs/src/ops.rs`) |
| BASE-7 | pass | no commit made |
| BASE-10 | pass | only crate-scoped related tests (vr-fs; vr-search fence and project::; vr-core fence, document::, safe_replace, watch); no whole-suite run |
| BASE-11 | pass | no stash, checkout, restore, reset or branch switch; no tracked file moved or deleted (the only branch change was the fast-forward of my own isolated branch at the start, before any edit) |
| BASE-13 | pass | the only untracked file deleted was `crates/vr-fs/rel.txt`, created by this task's red run (listed above) |
| BASE-14 | pass | runs in the foreground through run-heavy.sh; the workspace guard ran as a background task with the turn ended, no wait loop |
| BASE-15 | pass | no process stopped; no pkill, killall or daemon stop |
| BASE-16 | pass | `## Reuse` table; R8 entries added to `.ai-dev-team/capabilities.md` |
| BASE-17 | pass | nothing installed or upgraded; nothing written into `$TEAM_TOOLS` |
| BASE-18 | pass | no agents started |
| BASE-19 | fail | the notes file was created at the start, but between the first line and the ENOSPC stop it has no progress lines (lost with the context, or never written; it cannot be told now), so the step-by-step record of that stretch is missing. Lines added since the resume. This cannot be fixed after the fact, so I am reporting it rather than claiming pass |
| BASE-24 | pass | no index or history command (add, rm --cached, reset, restore --staged, commit, stash) |
| BASE-25 | pass | Guard section: the profile guard as written, whole workspace, exit=0 |
| BASE-32 | pass | D46 and D47 implemented as written (rows above) |
| BASE-38 | pass | rustfmt only on this task's files (`crates/vr-core/tests/fence.rs`, `crates/vr-fs/src/conformance.rs`, `crates/vr-fs/src/ops.rs`, `crates/vr-fs/tests/fence.rs`, `crates/vr-fs/tests/place.rs`, `crates/vr-search/tests/fence.rs`); `cargo fmt --all --check` clean |
| BASE-45 | pass | AC-R6, AC-R7, AC-R17 are in `01_spec-remote.md`; no new criterion used |
| BASE-46 | pass | guard and fence tests ran after the last code change (red-check restores confirmed byte-equal, then rerun green) |
| BASE-49 | pass | run-heavy.sh and rule usage read from their files; no `--help` probes |
| COST-1 | pass | guard and crate test runs via run-heavy.sh; no browser |
| COST-2 | pass | only developer-role tests run |
| COST-3 | pass | no sleep or pgrep loops; resumed by the background task's notification |
| COST-4 | pass | no full-suite run |
| COST-8 | pass | reads and test runs batched; one edit pass per file |
| COST-9 | pass | nothing left running: the background guard task finished (exit 0); no server, watcher, emulator or browser started |
| COST-10 | pass | related set = the three crates' tests that import or name the changed files (`tests/fence.rs` ×3, `crates/vr-fs/tests/place.rs`, `racing_writer.rs`, lib tests) |
| COST-13 | pass | probe script at `qa-artifacts/R8/red.sh` |
| COST-16 | pass | guard output in `qa-artifacts/R8/guard.log`; only summary lines read |

n-a: BASE-8 (no dependency added or changed) · BASE-9 (no network entry point, query or secret; the boundary check this task adds is the fence, under SEC-R8) · BASE-12, BASE-40 (nothing written outside this repo) · BASE-20 (nothing removed) · BASE-21 (no secret in any output) · BASE-22 (no new env var, key, table or route name) · BASE-23 (each function has one entry path; LocalFs and the free functions are both tested) · BASE-26 (not a rewrite) · BASE-27, BASE-30, BASE-39, BASE-41, BASE-43 (no shared database, demo, schema, login or access rule) · BASE-28 (no third-party code changed) · BASE-29 (no signed-in browser) · BASE-31 (no container) · BASE-33 (relies on no other system's state) · BASE-34 (no blocked step) · BASE-35 (no `USER-n` applies to vr-fs or vr-search internals) · BASE-36 (library crates inside the app scope) · BASE-37 (not a runtime defect fix) · BASE-42 (no test parallelism, timeout or runner setting changed) · BASE-44 (no fake data adapter flow) · BASE-47 (no computed or shown value fixed) · BASE-48 (no machine or account state reported)
n-a: COST-5 (no browser, dev server or emulator) · COST-6 (no UI sweep or audit) · COST-7 (no API or DOM reading) · COST-11 (no e2e) · COST-12 (leader rule) · COST-14 (no CI or deploy wait) · COST-15, COST-17 (no goldens or snapshots) · COST-18 (no full-suite run) · COST-19, COST-20, COST-21 (qc measurement, re-check and failure-classification rules; no UI checks)
n-a: UI packs (REAL, EASE, SWEEP): no screen changed

## Round 1
- 2026-11-28T13:42:05+07:00 start: fix round 1 (QC 1-3, review 4-7) read.
- 2026-11-28T13:44:22+07:00 red tests written: vr-core tests/fence.rs (safe_replace and document through a folder link, dangling link, resolved checks inside allowed); Cwd guard in the three fence fixtures.
- 2026-11-28T13:47:54+07:00 red→green: vr-search plan-through-link 1 fail → wired; vr-fs local_fs_through_a_folder_link + check_doc assert 2 fail → wired. Helpers fence::check_resolved / check_resolved_parent used in document, watch, safe_replace, tree (+root), file_index, ops, place::is_dir, project, replace (fence before canonicalize); local copies deleted. Conformance cases added (watch_dirs/unwatch_dirs/unwatch, move folder, copy link, rename onto itself). Note: ran cargo fmt --all once by mistake (BASE-38); status shows only task files changed.
- 2026-11-28T13:51 related runs and guard green (below).

### Round 1 changes (findings → fix)
| # | Finding | Fix | Red → green |
|---|---|---|---|
| QC1 | safe_replace wrote through `allowed/link` | `fence_both` → `fence::check_resolved_parent` on both names (`crates/vr-core/src/safe_replace.rs`) | `safe_replace_through_a_folder_link_is_refused` FAILED → ok |
| QC2 | Document open / Save As through a folder link | every `fence::check` in `crates/vr-core/src/document.rs` (DiskStamp::of, save_as, save_as_seen, write_to ×2, load, create_temp, DiskVersion::of_path) → `check_resolved` | vr-core `document_through_a_folder_link_is_refused`, `a_dangling_link_in_an_allowed_dir_is_refused` FAILED → ok; vr-fs `local_fs_through_a_folder_link_is_refused` FAILED (is_dir followed the link; the doc calls were already refused by the vr-core fix) → ok after `place.rs` is_dir → `check_resolved` |
| QC3 | plan_replace / plan_replace_roots read through a link root | roots and files fenced with `check_resolved` before canonicalize / read (`crates/vr-search/src/replace.rs`); `open_regular` → `check_resolved` (`project.rs`) | `replace_preview_through_a_folder_link_is_refused_before_reading` FAILED → ok |
| R4 | copied fence-plus-resolved logic | one pair in `crates/vr-core/src/fence.rs`: `check_resolved`, `check_resolved_parent` (shared `resolve_from`: nearest existing ancestor, a dangling or unreadable one refused); used in watch.rs (watch, watch_dir, watch_dirs), tree.rs, file_index.rs, project.rs, replace.rs, ops.rs, safe_replace.rs, document.rs, place.rs; deleted `watch::fence_resolved`, `tree::fenced_dir`, `project::fenced_dir`, the inline watch checks, and the ops parent loop (`ops::fenced` is now a one-line map to `FsOpError`) | covered by the rows above + `resolved_checks_pass_inside_allowed_dirs` (passed at red time: the helpers existed but nothing called them yet) |
| R5 | tree root not fenced; replace canonicalize before fence | `Tree::children` also `check_resolved(&self.root)`; replace fences first | no red possible for the root check: `dir` must lie under `root`, so a root that resolves outside always makes `dir` refused first (defense in depth, noted) |
| R6 | relative-path tests could write into the crate | `Cwd` guard in all three fence fixtures (first field: set_current_dir to the tempdir under LOCK, restored on drop) | the existing `rel.txt` / `relative.txt` asserts now look in the tempdir |
| R7 | conformance gaps; check_doc unasserted | new cases `copy_keeps_a_link_a_link`, `watch_dirs_and_unwatch_follow_the_set` (watch_dirs, unwatch_dirs, unwatch); rename onto itself in `rename_never_replaces`; moving a folder in `move_to_moves_into_a_folder`; vr-fs fence: `check_doc` with state ChangedOnDisk must stay ChangedOnDisk (not read → never InSync) | check_doc assert FAILED (kept InSync from the document's earlier state) → set ChangedOnDisk first, asserted kept. The conformance additions cover behaviour that already worked, so they passed on their first run (a coverage gap, not a defect) |

Reuse note: the `Cwd` guard is a 12-line struct in each of the three fence test binaries. vr-core's own integration tests cannot see `vr_core::testutil` without a Cargo.toml change, which is outside this round.

### Round 1 commands (real output, trimmed; logs in `qa-artifacts/R8/`)
- red: `cargo test -p vr-core --test fence` → FAILED, 14 passed / 3 failed (safe_replace_through_a_folder_link_is_refused, document_through_a_folder_link_is_refused, a_dangling_link_in_an_allowed_dir_is_refused)
- red: `cargo test -p vr-search --test fence` → FAILED, 6 passed / 1 failed (replace_preview_through_a_folder_link_is_refused_before_reading)
- red: `cargo test -p vr-fs --features test-util --test fence` → FAILED, 6 passed / 2 failed (local_fs_through_a_folder_link_is_refused at `!place.is_dir(&link)`, local_fs_refuses_decoy_paths at check_doc left: InSync)
- green: `run-heavy.sh cargo test -p vr-core` → lib 170 passed / 2 ignored, fence 17 passed (exit 0, `r1-core.log`)
- green: `cargo test -p vr-fs --features test-util` → lib 72 passed / 1 ignored (2 new conformance cases), fence 8, place 5, racing_writer 2
- green: `run-heavy.sh cargo test -p vr-search` → lib 43 / 1 ignored, fence 7, racing_writer 2 (exit 0, `r1-search.log`)
- guard (BASE-25), as written, whole workspace: `run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'` (2026-11-28T13:51:26+07:00, `guard-r1.log`) → `Finished dev profile [unoptimized + debuginfo] target(s) in 46.72s`, `exit=0` (same out-of-scope R1 manifest `unused dependency` warnings as before)

### Round 1 rule compliance (changes from the table above; other rows unchanged)
| Rule | Status | Evidence |
|---|---|---|
| AC-R17 | pass | QC1–QC3 link escapes refused: the red → green rows above |
| SEC-R8 | pass | every local fs entry point in vr-core / vr-fs / vr-search goes through `check_resolved` or `check_resolved_parent` (R4 row) |
| D46 | pass | safe_replace write functions resolve the folder of both names (QC1 row) |
| D47 | pass | `watch_dirs` → `fence::check_resolved`; `watch_dirs_refuses_a_symlink_in_an_allowed_dir_that_leads_out` ok |
| BASE-3 | pass | red runs listed above; R5 root check and the R7 coverage cases explained |
| BASE-16 | pass | one helper pair in vr-core fence.rs, local copies deleted; capabilities entry updated |
| BASE-19 | pass (this round) | progress lines with `date` after each step of Round 1 |
| BASE-25 | pass | guard line above, exit=0 |
| BASE-38 | fail | I ran `cargo fmt --all` once (meant to run rustfmt on the changed files). The status shows no file outside the task changed, because the tree was already formatted. Reported, not hidden |
| BASE-51 | pass | each finding got a test seen failing before its fix (or a stated reason why none can fail), then the related set of the changed files was rerun: vr-core, vr-fs --features test-util, vr-search |
| COST-9 | pass | nothing left running: both background runs finished; no server, watcher or browser started |
