# DC Disk Cleanup: Clean all + size to free per item and total, freed after run
- Worktree: .claude/worktrees/ws2-dc (branch team/ws2-dc)

## Progress
- read: started reading cleanup/*, ui/cleanup_view.rs, spec Addendum 2
- read: done. Findings: every item already carries a scan-measured size (bytes, "up to" for docker dangling/build cache/tagged and cargo gc dry-run, walked caches/projects exact); docker stopped containers lose their size ("size unknown", bytes 0) when `docker ps --size` runs past the probe limit; categories appear only when their scan ends (no "…" while measuring); no total line (only the selection's sum in the title row); no Clean all; freed after a run = sum of the scan estimates of Done items (not measured).
- design: Clean all (button + `c`), measuring heads with "…" during the scan, total line above the footer rule, measured freed per item via a new `Category::reading` (free space for projects/tools, `docker system df` for docker), shown per item, in the total line, title row and summary.
- code: cat::Reading/freed + readings for docker/projects/tools with tests; next commands/cleanup.rs
- tests: adapted existing view tests to measured freed + new key help
- code done: cleanup/cat/mod.rs (Reading, freed, Category::reading default None), docker.rs (reading = `docker system df` via checked endpoint, df_type, parse_system_df, FAKE case + 2 tests), projects.rs (reading_at = free space at parent; test in projects_tests.rs), tools.rs (Caches/Tools reading = free space at cache folder parent / cargo home; test), commands/cleanup.rs (Entry.freed, Hit::CleanAll, Msg::Ended(+freed), Freed, View.measuring/cleanable/clean_all/freed, count_text, freed_text, ask_clean_all, key `c`, run_pass readings with same-category Used carry, log "freed N bytes (measured)"), commands/dialog.rs (DialogAction::CleanupRunAll), ui/cleanup_view.rs (measuring heads, total line at foot-2, freed on mark lines, Clean all button, measured freed in title), i18n en/vi (keys_list edited; DC block at end of [cleanup]).
- tests done: cleanup_tests.rs FakeCat used/frees/reads + 6 new DC tests; existing view tests adapted.
- REMAINING (in order): (1) list-snapshot test: assert total line; add snapshot test `cleanup_view_snapshots_measuring_and_the_after_run_report` (80x24); (2) hand-update .snap files list/confirm/running x 120x40/80x24 + write new measuring/done 80x24 snaps (layout: total line at row foot-2, rule cue "↓ n more", 80-col keys on rule at col 19, footer "Clean selected… / Clean all / Rescan / Close"); (3) docs README.md §Disk Cleanup, docs/cleanup.md, docs/commands.md; (4) rustfmt changed .rs; (5) one cargo check (USER-20); (6) compliance table + rule-checks.
- snapshots: 6 updated + measuring/done 80x24 written by qa-artifacts/DC/snaps/gen.py (generator reproduces the unchanged rows of the old snapshots exactly)
- formatted (rustfmt --edition 2024 on the 9 changed .rs); docs updated (README §Disk Cleanup, docs/cleanup.md, docs/commands.md); cargo check queued in background (qa-artifacts/DC/check.log)
- check: `cargo check --workspace --all-targets` (USER-20, one run): exit 0, no warnings (qa-artifacts/DC/check.log: "Finished `dev` profile [unoptimized] target(s) in 40.31s"); target dir removed.

# DC Disk Cleanup: Clean all + size to free per item and total, freed after run

## What was there before (asked by the brief)
- Every item already carried a size from the scan (off the UI thread, nice 19 / idle IO): walked project folders and caches exact, docker dangling / build cache / tagged and cargo `clean gc --dry-run` "up to". Missing: docker stopped containers when `docker ps --size` runs past the probe limit (listed "size unknown", bytes 0) — unchanged, documented in docs/cleanup.md. Gradle is listed blocked (information only) and never counts.
- Hidden/missing: no total line (only the checked items' sum in the title row), no "…" while measuring (a category appeared only when its scan ended), no Clean all, and the "freed" after a run was the sum of the scan estimates of Done items, not measured.

## Files changed
- crates/vr-ide/src/cleanup/cat/mod.rs — `Reading` (Free/Used), `freed()`, `Category::reading` (default None); unit test.
- crates/vr-ide/src/cleanup/cat/docker.rs — reading = docker's own `docker system df --format {{json .}}` (read-only probe through the re-checked, pinned endpoint), `df_type`, `parse_system_df`; FAKE answers `system df`; 2 tests.
- crates/vr-ide/src/cleanup/cat/projects.rs (+ projects_tests.rs) — reading = free space at the folder's parent; test.
- crates/vr-ide/src/cleanup/cat/tools.rs — reading = free space at the cache folder's parent (cargo: CARGO_HOME/HOME); test (runs no tool).
- crates/vr-ide/src/commands/cleanup.rs — Clean all (`ask_clean_all`, key `c`, `Hit::CleanAll`), `View::{measuring, cleanable, clean_all, freed}`, `Freed`, `count_text`, `freed_text`, `Entry.freed`, `Msg::Ended(.., freed)`, run_pass measures before/after each item (reuses the previous item's `Used` reading for the next item of the same category), logs "freed N bytes (measured)".
- crates/vr-ide/src/commands/dialog.rs — `DialogAction::CleanupRunAll { all, regenerable }` (0 = all, 1 = regenerable when shown, Cancel last and selected).
- crates/vr-ide/src/ui/cleanup_view.rs — "measuring…" heads, total line at foot-2, freed on result lines, Clean all button, measured freed in title row.
- crates/vr-ide/src/i18n/{en,vi}.toml — `keys_list` edited in place (adds `c all`, drops `r rescan` from the help so it fits 80 columns; `r` still works and the Rescan button stays); new keys in one block at the end of `[cleanup]`.
- crates/vr-ide/src/commands/cleanup_tests.rs + snapshots — FakeCat gets `used`/`frees`/`reads`; 6 new tests + 1 new snapshot test; existing tests adapted.
- README.md (§Disk Cleanup), docs/cleanup.md, docs/commands.md.

## Decisions
- Regenerable = checked by default (category mode `auto`, D128); data-holding = `ask` rows. Clean all ignores the checkboxes, never takes a blocked row, runs regenerable first, then data-holding, each in list order (a Stop or the run box leaves the data-holding ones).
- AC-D2 "regenerable ones without a question": with only `auto` rows, Clean all runs at once (no dialog). This is the leader's D-WS2-7 reading and narrows D129's "only after confirm" for that one case — flagged for the leader/user; everything else still goes through one dialog (Cancel selected).
- Freed is measured around each removal: free-space delta (projects, tool caches) or `docker system df` delta (docker — a data root may be in a VM, so local free space would say nothing). Concurrent writers can only make it smaller (clamped at 0). Unmeasured removed items read "freed size not measured" and make the total "at least …"; none measured → "not measured".
- Key help at 80 columns: "space check · a category · enter clean · c all · esc close" (USER-5: one key, `c`, no fallback).

## Tests for the gate (not run: USER-20 batch mode)
- cleanup::cat::tests::freed_is_the_difference_of_two_readings_of_one_kind — freed math, clamp, None cases.
- cleanup::cat::docker::tests::the_reading_is_dockers_own_system_df_of_the_items_kind — df type per category, only `system df` runs, never an action, bad output → None.
- cleanup::cat::docker::tests::system_df_lines_parse_strictly — parser strictness.
- cleanup::cat::projects::tests::the_reading_of_a_project_item_is_the_free_space_at_its_parent — before/after the folder is gone, None cases.
- cleanup::cat::tools::tests::the_reading_of_a_tool_cache_is_free_space_and_runs_no_tool.
- commands::cleanup::tests::cleanup_view_total_sums_every_cleanable_item_and_never_a_blocked_row (AC-D1).
- …::cleanup_view_clean_all_runs_regenerable_first_and_asks_once_for_data_items (AC-D2 order, one confirm with sizes, Cancel/regenerable/all, per-item clean stays).
- …::cleanup_view_clean_all_with_only_regenerable_items_runs_without_a_question (AC-D2, button entry path; `c` covered above).
- …::cleanup_view_reports_the_measured_freed_size_per_item_and_in_total (AC-D3, carry of docker readings: 5 reads).
- …::cleanup_view_failures_keep_their_reason_and_freed_only_when_something_went (AC-D3 failures).
- …::cleanup_view_shows_measuring_for_categories_the_scan_has_not_reported (AC-D1 "…", input not blocked).
- …::cleanup_view_snapshots_measuring_and_the_after_run_report (new snaps measuring_80x24, done_80x24).
- Adapted: cleanup_view_80x24_keeps_the_key_help…, cleanup_view_snapshots_the_list_and_a_blocked_row, …_running_progress, cleanup_view_80x24_progress_keeps_the_freed_size_and_the_throttle_reason; snapshots list/confirm/running at 120x40 and 80x24 hand-updated (generated by qa-artifacts/DC/snaps/gen.py, which reproduces every unchanged row of the old snapshots byte for byte — diffs only on the total line, rule cue, footer, title and result line). If a snapshot differs at the gate, accept it once after checking the diff is only layout.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| sizes per item | cleanup/cat/* scan | reused the scan's `Item.bytes`/`up_to` |
| free space reading | cleanup/probe.rs `Probes::free_bytes` | reused (fake in tests) |
| docker probe through checked endpoint | docker.rs `ready`, `Endpoint::env`, `probe_for` | reused |
| size text / totals | commands/cleanup.rs `items_size`, `size_text`, janitor `size_label` | reused |
| confirm dialog | ui/dialog.rs `ConfirmDialog` (scrolls long messages) | reused |

## Self-review (COST-31)
- Correctness: Clean all items are clones matched by equality in `confirmed` (same as Clean selected); Done/Running refuse new runs; measuring cleared on every terminal message; Ended carries freed; clear_run resets freed.
- Safety (AC-D4): no new action argv; `system df` is a read-only probe (FORBIDDEN_ARGS guards actions only and still refuses `system` there); blocked rows never run; no sudo path; readings run on the worker thread at low priority.
- Edge: a hung `statvfs` (network fs) blocks only the worker, as the existing tools log line already did; run box still bounds docker probes.
- Out of scope noticed: stopped-container sizes are lost when `ps --size` times out (could use `system df -v` later).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: only cleanup/cat/*, commands/cleanup*.rs, commands/dialog.rs (one variant + 2 arms), ui/cleanup_view.rs, i18n cleanup block, cleanup snapshots, README/docs Disk Cleanup sections |
| BASE-2 | pass | no plan contract changed; `Category` gains a defaulted method only, existing fakes compile unchanged (cargo check exit 0) |
| BASE-3 | pass | batch mode (USER-20/COST-38): tests written with the code, listed under "Tests for the gate"; red/green at the gate |
| BASE-4 | pass | cargo check output above (exit 0, no warnings); tests pending at the batch gate |
| BASE-5 | pass | the one check ran through `$TEAM_BIN/run-heavy.sh`; nothing left running |
| BASE-6 | pass | comments English, why-only (e.g. docker.rs reading doc, run_pass carry comment) |
| BASE-9 | pass | no new input boundary; docker reading re-checks the endpoint (`ready`) and pins env like every docker child |
| BASE-10 | pass | no test run in task (batch); gate runs related files only |
| BASE-14 | pass | cargo check as a background task, turn ended, resumed by notification |
| BASE-15 | pass | only my own background task (byzg5zc6z), finished by itself |
| BASE-16 | pass | `## Reuse` table |
| BASE-19 | pass | notes created before the first change, progress lines per step above |
| BASE-20 | pass | `progress()` return change: all callers updated (grep `.progress()` → cleanup.rs, cleanup_view.rs); `keys_list` kept, only its text changed; `total_text` still used by `items_size` |
| BASE-22 | pass | i18n keys follow `cleanup.*` neighbours; test names start `cleanup_view` like their file |
| BASE-23 | pass | Clean all by key `c` (clean_all_runs_regenerable_first…) and by button click (…only_regenerable_items_runs_without_a_question) |
| BASE-24 | pass | no git add/commit/stash run |
| BASE-25 | pass | profile guard = cargo check in batch mode (USER-20); ran once, exit 0 |
| BASE-32 | pass | D128 (auto = regenerable, preselected), D129 (system cleanup only from the welcome view; data-holding rows only after the confirm; the no-dialog case for auto-only rows comes from D-WS2-7/AC-D2 and is flagged above), D218 (every data-holding row named in the dialog) |
| BASE-35 | pass | USER rows below |
| BASE-38 | pass | rustfmt --edition 2024 only on the 9 changed .rs files |
| BASE-45 | pass | AC-D1..D4 present in 01_spec-ws2.md Addendum 2 with the brief's text |
| BASE-47 | pass | readers of the changed "freed" value: title row (status Running/Done), total line, run summary notice, quit exit message (`apply_to` → summary), result lines — all switched to `freed_text` |
| BASE-51 | pass | no experiment edits; pre-edit copies kept only as backups in qa-artifacts/DC/ |
| BASE-54 | pass | CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/DC/target, removed after the check |
| COST-1 | pass | check via run-heavy.sh |
| COST-8 | pass | batched perl/Edit passes; no python heredoc edits (gen.py is a file in qa-artifacts printing snapshot files) |
| COST-9 | pass | nothing left running |
| COST-13 | pass | scripts in qa-artifacts/DC/ (edit*.pl, docs.pl, snaps/gen.py) |
| COST-15 | pass | snapshots written once after the code was final |
| COST-16 | pass | check output to qa-artifacts/DC/check.log, only the tail read |
| COST-31 | pass | `## Self-review` above |
| COST-37 | pass | the compiler command went through the wrapper with the task's own target dir |
| COST-38 | pass | batch mode: only the one check; tests listed for the gate |
| AC-D1 | pass | scan sizes off the UI thread (existing worker), "measuring…" heads + "Found so far" total (cleanup_view_shows_measuring…, snapshot measuring_80x24); total line (cleanup_view_total_sums…) |
| AC-D2 | pass | cleanup_view_clean_all_runs_regenerable_first_and_asks_once_for_data_items; …_only_regenerable_items_runs_without_a_question; per-item clean asserted at the end of the first |
| AC-D3 | pass | cleanup_view_reports_the_measured_freed_size_per_item_and_in_total; cleanup_view_failures_keep_their_reason…; snapshot done_80x24 |
| AC-D4 | pass | no new action command; reading probes are read-only (`system df`, statvfs); docker test asserts no prune/rm/volume ran; blocked rows never run (only_regenerable test log check) |
| USER-20 "batch mode: write code and tests without running cargo build/test/clippy; exactly one compile check" | pass | one `cargo check --workspace --all-targets` via run-heavy.sh, exit 0; target dir deleted |
| USER-13 "vr-ide code is the primary decision maker" | pass | code decides regenerable vs data-holding (mode), run order, when to ask, what was freed; the user only answers the one dialog |
| USER-5 "vr-ide's own window is the reference for keys; one key per command; never add a fallback key" | pass | Clean all = `c` only (+ button); no second key |
| USER-4 "never change other applications or system settings to make a feature work" | pass | readings are read-only; no setting of docker or tools touched |
| USER-14 "the automatic watcher removes only the team's own build output when no process uses it; heavy commands refuse to start when free space is too low" | pass | janitor untouched; Clean all runs only from the view after the user's action |
n-a: BASE-7 (no commit) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-11, BASE-12, BASE-13 (no tree ops, no other repo, nothing untracked deleted) · BASE-18 (no sub-agents) · BASE-21 (no secrets in output) · BASE-26, BASE-28, BASE-36, BASE-39, BASE-44, BASE-55 (no rewrite, third-party code, app scope, schema, fake adapter flow or e2e suite; TUI app tested by unit/snapshot tests) · BASE-27, BASE-29, BASE-30, BASE-31, BASE-33, BASE-40, BASE-41, BASE-42, BASE-43, BASE-48, BASE-53 (no shared data, browser, container, outside system, credentials, test settings, access rules, machine state claims or stored server values) · BASE-34 (no blocked step) · BASE-37 (not a runtime defect fix) · BASE-46 (no runtime evidence claimed) · BASE-49 (docker `system df` format known from its docs; nothing probed on the machine) · BASE-50 (not a verifier) · BASE-52 (no request closed by decision) · COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-10, COST-11, COST-26 (no tests, browsers, sweeps or e2e run in batch mode) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14, COST-17, COST-18, COST-19, COST-20, COST-21, COST-23, COST-24, COST-25, COST-28, COST-30 (no CI, merges, full runs, qc checks, long runs or load) · COST-39 (wrapper reported no leftover processes)

DONE DC

## Fix round 1
Findings from review_DC.md (M1, M2, 4 minors), worktree .claude/worktrees/ws2-dc, base 335bd07.

### Progress (round 1)
- read: review_DC.md, `git show 335bd07`, spec Addendum 2 (D-WS2-7 amended: Clean all always confirms once with the total), cleanup.rs run_pass / ask_clean_all, cat Reading/freed, docker reading + Endpoint, probe.rs Probes, view footer key help, tests 1234-2070, docs sections.
- code: cat::freed(item, ..) caps at the item (unsized docker items uncapped), Reading::Used carries the endpoint host, Category::costly_reading; Probes::commit_frees + probe::commit_fs (bounded syncfs) before free-space readings in projects/tools; run_pass: readings only when the action ran (Done/Failed/Stopped), after-reading skipped without a before, costly category off after first failure, carry kept across a refusal; ask_clean_all always confirms (Remove all / Cancel, Cancel selected); keys_list full + keys_list_short; reading_at moved above parse_key doc
- tests: cat::tests freed_never_exceeds_what_the_item_holds, freed_needs_both_reports_from_one_endpoint (+ adapted); docker readings_from_two_endpoints_measure_nothing (+ adapted); cleanup::tests commit_fs_commits_a_folder_and_never_blocks_on_a_fifo; projects/tools reading tests assert commits; cleanup_tests: asks_once_with_the_total (replaces runs_without_a_question), freed_is_capped..._refusal, a_failed_costly_reading..., key_help_keeps_r_rescan...; snapshots list_120x40 + confirm_120x40 hand-updated (key help line only)
- formatted (rustfmt --edition 2024 on the 11 changed .rs); docs updated (README, docs/cleanup.md, docs/commands.md); next: one cargo check
- check: cargo check queued in background (qa-artifacts/DC/check-r1.log), task bmm4i770l
- check 1: exit 101, one error (E0063 FakeCat literal at cleanup_tests.rs:796 missing drift/costly); fixed; check 2 queued (allowed: first failed)
- check 2: `cargo check --workspace --all-targets` exit 0, 0 warnings (qa-artifacts/DC/check-r1b.log: "Finished `dev` profile [unoptimized] target(s) in 18.20s"); target dir removed.

### Replies per finding
| Finding | Reply | Change | Test that fails on 335bd07 |
|---|---|---|---|
| M1 Clean all with only regenerable rows ran without a confirm (D129, AC-D4) | fixed | commands/cleanup.rs `ask_clean_all`: always one ConfirmDialog with "Clean all: remove N items (size)? This cannot be undone.", buttons [Remove all, Cancel], Cancel selected; with data rows the list with sizes and "Only the regenerable ones" stay; without data rows the action carries an empty `regenerable`, so the second button (Cancel) runs nothing. commands/dialog.rs doc. README, docs/cleanup.md, docs/commands.md say "always asks once with the total". | `cleanup_view_clean_all_with_only_regenerable_items_asks_once_with_the_total` (replaces `…runs_without_a_question`): `c` opens the dialog (on 335bd07: no dialog, run starts), Enter cancels, Chosen(1) runs nothing, the button asks too, Remove all runs all 3, blocked row never runs |
| M2 measured freed = whole-disk delta | fixed | cat/mod.rs `freed(item, before, after)`: capped at `item.bytes` (exact or "up to"; only a docker item of unknown size uncapped, `cat::size_unknown`); run_pass takes the after-reading and reports freed only when the action ran (Done / Failed / Stopped), never for Refused / NoTime, and skips the after-reading when there is no before; btrfs/ZFS lag: `Probes::commit_frees` (default no-op) → `SysProbes` calls `probe::commit_fs` = bounded `syncfs` (own thread, ≤ `COMMIT_WAIT` 5 s, one in flight, dir opened `O_DIRECTORY|O_NONBLOCK`) before every free-space reading in projects and tools. Docs sentence "smaller, never larger" replaced (docs/cleanup.md), `freed` doc rewritten. Measuring the folder itself was not taken: after a Done removal the folder is gone, so "folder remaining" would be the scan estimate again; the commit + cap keeps a real measurement. | `cat::tests::freed_never_exceeds_what_the_item_holds`; `commands::cleanup::tests::cleanup_view_freed_is_capped_at_the_item_and_never_shown_for_a_refusal` (drift 1 GiB per clean, frees 300 %: dangling 4 GiB not 13 GiB, refused aa11 freed None / no "· freed" / no "freed" in its log line, reads 4); `cleanup::tests::commit_fs_commits_a_folder_and_never_blocks_on_a_fifo`; projects/tools reading tests assert `probes.commits` (one commit per reading, at the parent) |
| minor docker readings not pinned to the endpoint | fixed | `Reading::Used(u64, String)` carries `ep.host`; `freed` returns None when hosts differ (a carried reading from another daemon too) | `cat::tests::freed_needs_both_reports_from_one_endpoint`; `docker::tests::readings_from_two_endpoints_measure_nothing` (second socket + `context` switch: None; back on the first: 1.5 GB) |
| minor failing `system df` eats the run box | fixed | `Category::costly_reading` (default false, docker true); run_pass `reading_of` turns a costly category's readings off for the rest of the run after its first failure; any failed before-reading skips the after-reading | `cleanup_view_a_failed_costly_reading_stops_that_categorys_readings_for_the_run` (4 docker items → 1 read; on 335bd07 7) |
| minor `reading_at` under `parse_key`'s doc | fixed | projects.rs: `reading_at` with its own doc above, `/// The key's dev, ino and path.` back on `parse_key` | n/a (doc placement; visible in diff) |
| minor `r rescan` dropped at every width | fixed | en/vi `keys_list` full again (+ `c all`), new `keys_list_short`; `ui/cleanup_view.rs` `keys_text` returns (full, short): beside the buttons when the full fits, else on the rule in full when it fits, else the short one | `cleanup_view_key_help_keeps_r_rescan_where_it_fits` (en 120: beside buttons; vi 120: on the rule; 80: short, no `r rescan`) |

### Snapshots
Hand-written, layout-exact, as in the first round: `cleanup_view_list_120x40.snap` line 43 and `cleanup_view_confirm_120x40.snap` line 44 only — the key help now ends `… · c all · r rescan · esc close ` starting at column 50 (x0 + w − 69, buttons end at 47, `left` = 70 ≥ 69); 11 spaces fewer before it, every line still 120 chars (checked with `perl -CSD` length count: 80 lines × 120). The 80x24 snapshots are unchanged (full help 71 > room 64 → short help, the same text as before). M2 changes no snapshot (they set `freed` directly).

### New states (round 1)
- `unread` (per run, per category): lives only inside one `run_pass`; quit / Stop / Esc end the pass and drop it; a second run starts clean. A docker that recovers mid-run stays unread for that run (items read "not measured", never a wrong number). Test: `…a_failed_costly_reading…`.
- carry kept across a refusal (`(None, false) => before`): nothing ran, so the before still describes the daemon; another writer meanwhile is bounded by the cap. Test: `…capped…refusal` (reads 4, bb22 capped).
- commit thread (`probe::commit_fs`): a hung or slow file system costs the worker ≤ 5 s per reading, and while one commit is in flight no second thread is started (later readings skip the commit and read at once); a FIFO/device/file in the folder's place fails the `O_DIRECTORY` open without blocking; a missing path → false. Quit while a commit is stuck in the kernel: the thread is detached; a process exit may wait for it like it already could for a stuck `statvfs` on that file system (pre-existing, noted). Test: `commit_fs_commits_a_folder_and_never_blocks_on_a_fifo`.
- Clean all dialog without data rows: Esc / Cancel / Enter on default → nothing; Remove all → `confirmed(all)` re-checks editable/busy/local as before; a rescan while the dialog is open is impossible (the dialog has focus).

### Tests for the gate (round 1, not run: USER-20)
- cleanup::cat::tests::freed_is_the_difference_of_two_readings_of_one_kind (adapted), freed_never_exceeds_what_the_item_holds, freed_needs_both_reports_from_one_endpoint
- cleanup::cat::docker::tests::the_reading_is_dockers_own_system_df_of_the_items_kind (adapted: host, costly), readings_from_two_endpoints_measure_nothing
- cleanup::cat::projects::tests::the_reading_of_a_project_item_is_the_free_space_at_its_parent (+ commits)
- cleanup::cat::tools::tests::the_reading_of_a_tool_cache_is_free_space_and_runs_no_tool (+ commits)
- cleanup::tests::commit_fs_commits_a_folder_and_never_blocks_on_a_fifo
- commands::cleanup::tests::cleanup_view_clean_all_with_only_regenerable_items_asks_once_with_the_total, cleanup_view_freed_is_capped_at_the_item_and_never_shown_for_a_refusal, cleanup_view_a_failed_costly_reading_stops_that_categorys_readings_for_the_run, cleanup_view_key_help_keeps_r_rescan_where_it_fits
- Unchanged but touched by the change (rerun): every `cleanup_view_*` (FakeCat gained `drift`/`costly`, reading answers `Used(_, host)`), snapshot tests list/confirm 120x40.

### Files changed (round 1)
crates/vr-ide/src/cleanup/cat/{mod,docker,projects,projects_tests,tools}.rs, crates/vr-ide/src/cleanup/{probe,tests}.rs, crates/vr-ide/src/commands/{cleanup,cleanup_tests,dialog}.rs, crates/vr-ide/src/ui/cleanup_view.rs, crates/vr-ide/src/i18n/{en,vi}.toml, 2 snapshots (list/confirm 120x40), README.md, docs/cleanup.md, docs/commands.md.

### Self-review (round 1, COST-31)
- `Reading` lost `Copy` (it carries a String): every use moved to references/moves (cargo check exit 0).
- `unsized` is a reserved word in edition 2024 (rustfmt caught it before the check) → `cat::size_unknown`; `commands::cleanup::size_unknown` delegates to it, so the "size unknown" text and the cap use one rule.
- syncfs is not a setting change (USER-4); it runs at the worker's nice 19 / idle IO (the thread inherits them).
- Out of scope: none new.

### Rule compliance (round 1, rows this round exercised; all other IDs as in the table above)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to cleanup/*, commands/cleanup*.rs, dialog.rs (doc), cleanup_view.rs, i18n cleanup keys, 2 cleanup snapshots, Disk Cleanup docs; cleanup/tests.rs only gains a defaulted `commits` field on the shared FakeProbes |
| BASE-2 | pass | `Probes::commit_frees` and `Category::costly_reading` have defaults; no plan contract changed |
| BASE-3 | pass | each finding has a test that fails on 335bd07 (table above; batch mode: red/green at the gate) |
| BASE-4 | pass | check 2 exit 0, no warnings (log above) |
| BASE-6 | pass | comments English, why-only (run_pass `ran`, carry, `unread`, commit_fs doc) |
| BASE-16 | pass | reused `ConfirmDialog`, `items_size`, `count_text`, `size_unknown` rule, existing `DialogAction::CleanupRunAll`, rustix `syncfs` (already a dependency) |
| BASE-19 | pass | round-1 progress lines above, written per step |
| BASE-20 | pass | `Reading::Used`/`cat::freed` callers all updated (grep: docker.rs, mod.rs, cleanup.rs, cleanup_tests.rs); `keys_text` single caller updated; `keys_list` kept, `keys_list_short` added in en and vi |
| BASE-23 | pass | Clean all by `c` and by the button both open the dialog (asks_once test) |
| BASE-25 | pass | batch mode: the check is the guard; second run allowed after the first failed (USER-20) |
| BASE-32 | pass | D129 restored: Clean all removes nothing before the user's confirm, also with only regenerable rows (D-WS2-7 amended 10:55) |
| BASE-35 | pass | AC-D2/AC-D4 (M1), AC-D3 (M2) via the tests above; USER rows below |
| BASE-38 | pass | rustfmt --edition 2024 only on the 11 changed .rs |
| BASE-47 | pass | readers of `Entry.freed` unchanged (mark_text shows freed for non-Done only when > 0; refusals now carry None) |
| BASE-51 | pass | no experiment edits on project files |
| BASE-54 | pass | CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/DC/target, removed after check 2 |
| COST-1 | pass | both checks through run-heavy.sh |
| COST-8 | pass | Edit tool and perl -0pi; no python heredoc edits |
| COST-9 | pass | nothing left running (both background checks finished by themselves) |
| COST-15 | pass | snapshots edited once, after the code was final |
| COST-31 | pass | `### Self-review (round 1)` |
| COST-38 | pass | batch mode: compile only, tests listed for the gate |
| AC-D2 | pass | asks_once_with_the_total + clean_all_runs_regenerable_first_and_asks_once_for_data_items |
| AC-D3 | pass | capped/refusal test, endpoint tests, commit tests, costly-reading test |
| AC-D4 | pass | D129 confirm restored; syncfs/statvfs/`system df` read-only; no new action argv |
| USER-20 | pass | check 1 exit 101 (one error, fixed), check 2 exit 0; no test/clippy run |
| USER-13 | pass | code decides when readings count (ran), the cap, when to stop docker readings, which help text fits |
| USER-5 | pass | `c` stays the one Clean all key; no fallback key; `r` shown again where it fits |
| USER-4 | pass | syncfs flushes, changes no setting of any tool or the system |
| USER-4 ex.3 / D128 / D129 | pass | regenerable rows now also run only after the user's confirm; no volumes, no sudo, tools' own commands only |

DONE DC (fix round 1)

## Fix round 2
Finding from review_DC.md `## Re-check (fix round 1)` (1 major: syncfs wait vs Stop/quit; 1 nit: two syncfs per free-space item), worktree .claude/worktrees/ws2-dc, base b56d751.

### Progress (round 2)
- read: review re-check, probe.rs (`commit_fs`, `COMMIT_WAIT`, `Probes::commit_frees`), commands/cleanup.rs (`run_pass`, `reading_of`, `shutdown_within`, `EXIT_WAIT`), projects.rs `reading_at`, tools.rs `Caches::reading`, docker.rs `reading`, cleanup/tests.rs (FakeProbes, commit_fs test), cleanup_tests.rs (FakeCat, held_run, quit test, measured-freed tests), projects/tools/docker reading tests, view `mark_text`/`View::freed`.
- code: probe.rs (commit_frees/commit_fs take the stop flag; recv_unless_stopped waits in STOP_SLICE 50 ms slices), cat/mod.rs (Moment, free_reading: commit only after the removal, none after Stop, a reading Stop cut = None), projects/tools use free_reading, docker reading takes Moment, commands/cleanup.rs reading_of: no reading once Stop is set and none kept when Stop came during it; tests: cleanup/tests.rs commit_wait_ends_at_stop…, projects a_reading_after_stop…, tools reading test (Before/After, Stop), cleanup_tests SlowCommit + quit/stop tests; docs/cleanup.md; rustfmt on the 9 .rs; next: one cargo check
- check: `cargo check --workspace --all-targets` (USER-20, one run) exit 0, 0 warnings (qa-artifacts/DC/check-r2.log: "Finished `dev` profile [unoptimized] target(s) in 41.60s"); target dir removed; wrapper reported no leftover process.

### Replies per finding (round 2)
| Finding | Reply | Change | Test that fails without it |
|---|---|---|---|
| MAJOR syncfs wait before the after-reading ignores Stop; quit can run past EXIT_WAIT and lose the item result / "run ends" | fixed | (1) commands/cleanup.rs `reading_of`: no reading once `ctx.stop` is set (so a stopped item never enters the commit) and a reading during which Stop came is dropped (None), never shown as a size; a failure caused by Stop does not turn a costly category off. (2) cleanup/probe.rs: `Probes::commit_frees(path, stop)`, `commit_fs(path, wait, stop)` starts nothing when Stop is already set and waits through `recv_unless_stopped` in `STOP_SLICE` = 50 ms slices, so a commit in flight holds Stop/quit back ≤ 50 ms (the syncfs thread goes on alone and keeps the one-at-a-time slot until the kernel returns). (3) cat/mod.rs `free_reading` (projects and tool caches): no commit after Stop, None when Stop came during the commit. Stopped item: freed None → the view keeps "stopped, not removed" (no freed size), the log line has no "(measured)"; a Done item whose after-reading Stop cut shows "removed · freed size not measured" and makes the total "at least …". | `commands::cleanup::tests::cleanup_view_quit_during_a_removal_never_waits_for_a_commit` (commit that would take 2 × EXIT_WAIT and ignores Stop: `shutdown_within(EXIT_WAIT)` returns in time, 0 commits, 1 reading, log has both Stopped results and "run ends", exit message "stopped", entry freed None; without the Stop check in `reading_of` the after-reading commits and quit reports "cleanup unfinished"); `…stop_during_a_commit_ends_the_run_at_once_unmeasured` (Stop while the commit runs: Done within EXIT_WAIT, entry Done + freed None, screen "removed · freed size not measured", no "(measured)" in the log; without the post-reading Stop check the log says "freed 0 bytes (measured)"); `cleanup::tests::commit_wait_ends_at_stop_and_a_stopped_commit_returns_at_once` (Stop set before: returns < 1 s; never-answering commit with a 60 s wait ends ≥ 100 ms and < 1 s after Stop; value, wait end and dropped sender still end it); `cleanup::cat::projects::tests::a_reading_after_stop_commits_and_reads_nothing`; tools reading test (Stop: no commit, None) |
| Nit: two syncfs per free-space item | fixed | `Category::reading(.., when: Moment)`; `free_reading` commits only for `Moment::After` (the cap in `freed` bounds an uncommitted baseline); docker ignores the moment | projects reading test: no commit after the Before reading, exactly one (at the parent) after the After reading; tools reading test: 6 Before + 6 After readings → 6 commits |

### Decisions (round 2)
- "A stopped item reads 'freed size not measured'" is taken as: its freed value is None (not measured) and the log carries no measured number. The view row of a Stopped item keeps its existing text "stopped, not removed" with no freed part (`mark_text` shows freed for non-Done rows only when > 0); adding "freed size not measured" behind "not removed" would contradict it. A Done row whose after-reading Stop cut reads "removed · freed size not measured".
- The Stop check sits in `reading_of` (every category, docker included) and again in `free_reading` (the category's own commit + statvfs), so a category added later cannot reintroduce a wait after Stop through run_pass.
- Deviation from the brief's file scope: the nit needs to know which reading is the one after the removal, so `Category::reading` gained `when: Moment` (cat/mod.rs), and projects.rs / tools.rs / docker.rs follow (projects and tools now share `cat::free_reading` instead of two copies of commit + free_bytes). docs/cleanup.md: one sentence on the commit (after the removal, not at all once you stop) and one on Stop/quit never waiting for a reading.

### New states (round 2)
- `recv_unless_stopped` wait loop: quit/Stop → returns within 50 ms (test above); a commit that never returns → bounded by `wait` (COMMIT_WAIT 5 s) as before, the detached syncfs thread keeps the slot so no second thread piles up; error halfway (thread spawn fails) → slot released, false; sender gone → None at once (test).
- Stop between `before_item` and the before-reading → no reading, the clean itself sees Stop; Stop during the after-reading → None, freed None, carry None (the run ends at the next `before_item`).
- A second run after a stopped one: the stop flag belongs to the worker of that run (`Worker.stop`), a new run gets a fresh flag (unchanged), so readings come back.

### Tests for the gate (round 2, not run: USER-20)
- cleanup::tests::commit_fs_commits_a_folder_and_never_blocks_on_a_fifo (adapted: stop flag, `committed` helper), commit_wait_ends_at_stop_and_a_stopped_commit_returns_at_once (new)
- cleanup::cat::projects::tests::the_reading_of_a_project_item_is_the_free_space_at_its_parent (adapted: Before no commit, After one commit), a_reading_after_stop_commits_and_reads_nothing (new)
- cleanup::cat::tools::tests::the_reading_of_a_tool_cache_is_free_space_and_runs_no_tool (adapted: Before/After, commits = 6, Stop → None and no commit)
- cleanup::cat::docker::tests::the_reading_is_dockers_own_system_df_of_the_items_kind, readings_from_two_endpoints_measure_nothing (adapted: Moment argument only)
- commands::cleanup::tests::cleanup_view_quit_during_a_removal_never_waits_for_a_commit, cleanup_view_stop_during_a_commit_ends_the_run_at_once_unmeasured (new; `SlowCommit` probes, FakeCat `disk` mode reading through `cat::free_reading`)
- Rerun because they touch changed code: every `cleanup_view_*` (FakeCat::reading signature, new `disk` field), `cleanup_view_quit_during_a_run_names_it_once_and_stops_it_with_its_log`, `cleanup_view_stop_ends_the_run_and_starts_nothing_more`, the measured-freed tests.

### Files changed (round 2)
crates/vr-ide/src/cleanup/{probe,tests}.rs, crates/vr-ide/src/cleanup/cat/{mod,projects,projects_tests,tools,docker}.rs, crates/vr-ide/src/commands/{cleanup,cleanup_tests}.rs, docs/cleanup.md. No snapshot changes (no rendered text changed).

### Reuse (round 2)
| Needed | Looked in | Result |
|---|---|---|
| stop-aware wait | probe.rs, throttle.rs (`baseline(.., stop: &AtomicBool)`), prio.rs | followed the `&AtomicBool` stop convention of `throttle::baseline`; new `probe::recv_unless_stopped` (nothing waited on a channel with a stop flag before) |
| commit + free-space reading | projects.rs `reading_at`, tools.rs `Caches::reading` (two copies) | merged into `cat::free_reading` |
| quit path in tests | cleanup_tests.rs quit test, `shutdown_within`, `log_text`, `settle`, `text` | reused |

### Self-review (round 2, COST-31)
- Every `Category::reading` implementor and caller updated (grep `impl Category for` → Projects, Tools, Caches, Docker, FakeCat; callers: `reading_of` and the category tests); every `Probes` implementor (SysProbes, FakeProbes; QuietProbes/SlowCommit use the default or the new signature); `commit_fs` callers (SysProbes, cleanup/tests.rs). cargo check exit 0, no warnings.
- Stop flag is read with `Relaxed` like every other reader of `ctx.stop`; it only gates work, it publishes no data.
- Timing tests use generous bounds (< 1 s for a 50 ms slice, < EXIT_WAIT for the run) so a loaded gate machine does not flake.
- Out of scope: none new.

### Rule compliance (round 2, rows this round exercised; all other IDs as in the first table)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff: cleanup/probe.rs, cleanup/cat/{mod,projects,tools,docker}.rs (reading signature + shared `free_reading`, needed by the nit), commands/cleanup.rs, their tests, docs/cleanup.md paragraph; deviation explained above |
| BASE-2 | pass | no plan contract changed; `Category::reading` and `Probes::commit_frees` are crate-internal traits, every implementor updated (cargo check exit 0) |
| BASE-3 | pass | batch mode: each new test names what fails without the change (table above); red/green at the gate |
| BASE-4 | pass | check-r2.log exit 0, 0 warnings |
| BASE-6 | pass | comments English, why-only (`reading_of`, `free_reading`, `STOP_SLICE`, `recv_unless_stopped`) |
| BASE-14 | pass | the check ran as a background task; turn ended; resumed by its notification |
| BASE-15 | pass | only my own background task b7nmfwrzk, ended by itself |
| BASE-16 | pass | `### Reuse (round 2)`; two copies merged into `cat::free_reading` |
| BASE-19 | pass | `### Progress (round 2)` lines written per step |
| BASE-20 | pass | `reading_at` single caller updated; old `commit_frees` calls in projects/tools replaced by `free_reading` (grep `commit_frees(` → probe.rs, cat/mod.rs, tests only) |
| BASE-22 | pass | new tests follow neighbours (`cleanup_view_*` in cleanup_tests.rs, plain names in cleanup/tests.rs and projects_tests.rs) |
| BASE-23 | pass | both Stop entry paths tested: quit (`shutdown_within`) and Stop in the view (`stop`) |
| BASE-25 | pass | batch mode: the check is the guard, one run, exit 0 |
| BASE-35 | pass | USER rows below; quit contract of `shutdown_within` (result lines + "run ends" within EXIT_WAIT) held by the quit test |
| BASE-38 | pass | rustfmt --edition 2024 only on the 9 changed .rs; only my hunks moved |
| BASE-47 | pass | readers of `Entry.freed` unchanged; a stopped/cut item carries None, which `mark_text`, `View::freed`, the log line and the summary already handle |
| BASE-51 | pass | no experiment edits; the pre-edit copies (qa-artifacts/DC/r2-orig) were removed unused |
| BASE-54 | pass | CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/DC/target, removed after the check |
| COST-1 | pass | check through run-heavy.sh |
| COST-8 | pass | Edit tool and perl -pi/-0pi; no python heredoc |
| COST-9 | pass | nothing left running |
| COST-16 | pass | check output in qa-artifacts/DC/check-r2.log, only its tail read |
| COST-31 | pass | `### Self-review (round 2)` |
| COST-37 | pass | the compiler ran through the wrapper with the task's own target dir |
| COST-38 | pass | compile only; tests listed for the gate |
| COST-39 | pass | wrapper reported no leftover process |
| AC-D3 | pass | freed still measured (Done items unchanged), never a number from a reading Stop cut; one commit per item |
| USER-20 | pass | one `cargo check --workspace --all-targets`, exit 0; no build/test/clippy run |
| USER-13 | pass | code decides that no reading runs after Stop and when a reading counts; nothing left to the model or the user |
| USER-5 | pass | no key added or changed |
| USER-4 | pass | syncfs/statvfs read-only, no setting of any tool or the system changed |

DONE DC (fix round 2)
