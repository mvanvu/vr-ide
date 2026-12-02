# S7 Search per place
Task: scope = roots of the active place at start; result rows store their `At`; opening a result uses the row's place; the search panel labels rows by their place. Worktree /home/rainy/DEV/vr-ide/.claude/worktrees/s7 (team/s7 at 03061b9), target dir target-s7. Nothing staged or committed.

## Progress
- [1] notes created; plan 02_plan-ssh-ws.md §1, §3, §5, §6 read.
- [2] code: search.rs (scope_place, start_at, remote_of, FileGroup.place/at(), Running.place, SearchPanel.place, open_result/tab_of, replace_allowed, in_workspace_at, set_scope, shown_place), search_panel.rs (place tag, place workspace), i18n 2 keys
- [3] tests written: search_tests (result_opens_in_its_place_after_focus_change, search_rows_are_labelled_by_their_place, replace_refused_for_results_of_an_ssh_place, workspace_folder_scope_is_the_active_files_place), remote_search_tests (remote_search_ssh_place_searches_its_server_and_opens_there, remote_search_result_opens_on_the_server_while_a_local_tab_of_its_path_is_focused); run1.sh (build + search tests) started in background, log qa-artifacts/S7/run1.log; free disk 19 GB at that point
- [4] run1: build ok 3m54s; 49 passed, 1 failed (my old-window panel assertion matched S4's tab-bar tag; it now checks only the find box). Added replace_never_changes_another_places_tab_of_the_same_path. Red batch A (m1 open via app.open_path, m3 no tag, m5 doc root on the window place; copies qa-artifacts/S7/*.mA.pre-mutation) running → run2A.log
- [5] batch A red: remote_search_result_opens_on_the_server_while_a_local_tab… (:482), remote_search_ssh_place_searches_its_server_and_opens_there (:441), result_opens_in_its_place_after_focus_change (:1525), search_rows_are_labelled_by_their_place (:1575), workspace_folder_scope_is_the_active_files_place (:1658); restored by cp, cmp → restored-identical. Batch B (m2 scope = window place, m4 replace_allowed always, m6 open_tabs unfiltered; copy *.mB.pre-mutation) running → run2B.log
- [6] batch B red: remote_search_ssh_place_searches_its_server_and_opens_there (:426), replace_never_changes_another_places_tab_of_the_same_path (:1638), replace_refused_for_results_of_an_ssh_place (:1608), result_opens_in_its_place_after_focus_change (:1545); restored by cp, cmp → restored-identical. rustfmt --edition 2024 on the 4 changed .rs files. run3.sh (related lib, remote_guard, fmt --check, clippy) running → run3.log
- [7] run3: related 330 passed, 3 failed under load (2 remote_file_tests Save As, 1 ai_team_tests matched by the `place` filter); each green alone, and `remote_file_tests:: ai_team_tests::` together green (71 passed): not mine. remote_guard 11 ok, fmt ok, clippy ok. capabilities.md S7 line. Free disk 21 GB → target-s7 kept (D125).

## Files changed (worktree team/s7)
- crates/vr-ide/src/commands/search.rs
  - `FileGroup.place` + `FileGroup::at()`: every row stores the `At` it was found with.
  - `Running.place`, `SearchPanel.place`: the place of the scope and results, fixed at start. `SearchPanel` has a hand-written `Default` because `PlaceId` has none.
  - `scope_place`: the old remote window → its place (B5); a folder scope → its own place; otherwise `active_place()`. Code decides (USER-13).
  - `start` → `start_at(place)`: LOCAL walks with `vr_search::search_roots`. An SSH place walks with `remote_of(place)`: the window's own link (as before), else `places.ssh(id).live().remote`. A place that is not connected is never searched on the local disk: results cleared, notice `search.not_connected`.
  - `attach_at(place, …)`. `attach` keeps its signature and uses the window place.
  - `drain`: root names come from `workspace_of(run.place)`. Sanitizing follows the run's place, not `is_remote()`.
  - `open_match` → `open_result(place, path)`.
    - A LOCAL result in a local window whose first same-path tab is LOCAL (or none) still uses `App::open_path`, which keeps the replace gate and the recent list.
    - Otherwise it uses the tab of `(place, path)` if one is open, else `place_jobs::open_at(app, place, path)`. A LOCAL result also takes the replace-gate claim.
    - The selection is set only when the result's own tab is active. A pending server open (`None`) is not selected.
  - `tab_of(place, path)`. `report_open_error_at(place, e)`, with `report_open_error` delegating to it using the window place.
  - `selection_seed`: `opened` carries the place.
  - `active_workspace_folder` → `Option<(PlaceId, PathBuf)>`: the active file's root in its own document's place, else the explorer row's root in the window place.
  - `in_workspace_at(place, folder)`. `in_workspace(app, folder)` keeps its signature and checks the window place, because S3 calls it.
  - `scope_ok(place)`, `scope_roots(place)`, `set_scope(place, folder)`; `set_folder` and `open_folder` use the window place (the explorer tree, find.rs). `open_scope` takes `Option<(PlaceId, PathBuf)>`.
  - `folder_label`: uses the scope's place workspace, sanitized for a server place.
  - `shown_place` (the results' place; the window place in the old remote window).
  - `roots_changed`: re-searches only when the results are for the window's place.
  - `paths_moved`: acts only when the results are for the window's place.
  - Esc after a replace searches again on the results' place.
  - Esc stops a running server walk by `run.place`.
  - Replace in Project:
    - `show`, `build_preview` and `apply` refuse results of a server place through `replace_allowed`, with notice `search.replace_local_only`.
    - `build_preview` plans only `place.is_local()` groups.
    - `open_tabs` counts only LOCAL tabs, so a server tab of the same path is never a replace buffer target and is never canonicalized on this disk.
- crates/vr-ide/src/ui/search_panel.rs
  - Root names and folders come from the results' place workspace (`workspace_of(app.search.place)`).
  - Rows of an SSH place get a `<target>:` tag (validated target, sanitized, cut to 16 cells, dim) before the file name.
  - No tag for LOCAL or for the old remote window's own place (B5).
- crates/vr-ide/src/search_tests.rs: helper `place_tab`; 5 tests (below).
- crates/vr-ide/src/remote_search_tests.rs: fixtures `two_places` (a LOCAL window plus a live SSH place on a real `RemoteFs`, or the old remote window), `local_tab`, `settle_jobs`, `active_text`; 2 tests.
- crates/vr-ide/src/i18n/en.toml, vi.toml: 2 keys (below).
- .ai-dev-team/capabilities.md: one S7 line.

## Tests added
- `search_tests::result_opens_in_its_place_after_focus_change` (AC-S2, SEC-S2)
  - A LOCAL search; the focus then moves to an SSH tab of the same path.
  - `search.next_result` opens a LOCAL tab with the match selected and leaves the SSH tab untouched; again from the SSH tab, it goes to the LOCAL tab and opens no third tab.
  - A search started with the SSH place active scopes to it: it is not connected, so nothing local is found and the notice is shown.
- `search_tests::search_rows_are_labelled_by_their_place`: an SSH place's rows show `bob@devbox: f.txt`; LOCAL rows show no tag.
- `search_tests::replace_refused_for_results_of_an_ssh_place` (SEC-S2): no preview and one notice; `apply` writes nothing; with the SSH place active, the replace row stays shut.
- `search_tests::replace_never_changes_another_places_tab_of_the_same_path` (SEC-S2): a local replace writes the local file on disk; the SSH tab of the same path keeps its text and is not modified.
- `search_tests::workspace_folder_scope_is_the_active_files_place`: an SSH tab gives `(ssh, root)`, a LOCAL tab gives `(LOCAL, root)`.
- `remote_search_tests::remote_search_ssh_place_searches_its_server_and_opens_there` (AC-S2, SEC-S2, LOCAL window plus a live SSH place)
  - The search walks the server (`needle server`, not the decoy); the row's `At` is `(ssh, W/a.txt)` and it is drawn as `bob@devbox: a.txt`.
  - With this machine's tab of the same path focused, `next_result` opens a server tab of the SSH place. The local tab and the decoy are unchanged, and a second step opens no third tab.
- `remote_search_tests::remote_search_result_opens_on_the_server_while_a_local_tab_of_its_path_is_focused` (B5 plus SEC-S2, old remote window)
  - The search walks the window's server even with a LOCAL tab focused.
  - The row opens a server tab, never the local tab of the same path.
  - The find box shows no tag.

## Commands run (CARGO_TARGET_DIR=target-s7; heavy runs via `$TEAM_BIN/run-heavy.sh`; scripts and logs in qa-artifacts/S7/)
- run1: `cargo test -p vr-ide --lib --no-run` → `Finished test profile … in 3m 54s`, no warnings. `-- search_tests:: remote_search_tests::` → `49 passed; 1 failed` (the test assertion fixed as in [4]).
- Red proofs (BASE-51). Copies are `qa-artifacts/S7/search.rs.mA.pre-mutation`, `search_panel.rs.mA.pre-mutation` and `search.rs.mB.pre-mutation`. Each was restored by `cp`; `cmp` → `restored-identical` both times.
  - Batch A (`run2A.log`), `test result: FAILED. 46 passed; 5 failed`:
    - m1 `open_match` through `app.open_path` (old routing) → `result_opens_in_its_place_after_focus_change` (:1525), `remote_search_ssh_place_searches_its_server_and_opens_there` (:441), `remote_search_result_opens_on_the_server_while_a_local_tab_of_its_path_is_focused` (:482) FAILED.
    - m3 no place tag → `search_rows_are_labelled_by_their_place` (:1575) FAILED.
    - m5 the doc root looked up in the window place → `workspace_folder_scope_is_the_active_files_place` (:1658) FAILED.
  - Batch B (`run2B.log`), `test result: FAILED. 47 passed; 4 failed`:
    - m2 scope = window place instead of `active_place()` → `result_opens_in_its_place_after_focus_change` (:1545), `remote_search_ssh_place_searches_its_server_and_opens_there` (:426) FAILED.
    - m4 `replace_allowed` always true → `replace_refused_for_results_of_an_ssh_place` (:1608) FAILED.
    - m6 `open_tabs` not filtered to LOCAL → `replace_never_changes_another_places_tab_of_the_same_path` (:1638) FAILED.
  - The mutations of a batch hit disjoint tests, apart from m1 and m2, which are named per line above.
- Final (run3.log):
  - `cargo test -p vr-ide --lib -- search_tests:: remote_search_tests:: place i18n_tests context_keys_tests explorer_menu_tests find_tests workspace_tests remote_file_tests` → `test result: FAILED. 330 passed; 3 failed; 3 ignored; … finished in 87.15s`. The 3 failures are below.
    - `remote_file_tests::remote_file_save_as_writes_a_new_server_file_and_asks_before_replacing` (:460)
    - `remote_file_tests::remote_file_untitled_save_as_leaves_other_files_versions_alone` (:1165)
    - `ai_team_tests::a_late_restart_answer_never_replaces_a_running_team_run` (:113)
    - Rerun alone → `3 passed`. `cargo test -p vr-ide --lib -- remote_file_tests:: ai_team_tests::` → `test result: ok. 71 passed; 0 failed`.
    - Not mine: timing under load (both heavy slots held by other agents' qc runs). No changed line is on their path: Save As reaches only `before_tab_opens`, which is unchanged.
  - `cargo test -p vr-ide --test remote_guard` → `test result: ok. 11 passed; 0 failed; … finished in 153.05s` (file unchanged).
  - `cargo fmt --all --check` → `fmt exit=0` (no output).
  - `cargo clippy --workspace --all-targets -- -D warnings` → `Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 1m 13s`, `clippy exit=0`.
- `git diff | grep -nE '\|\| true|&& false'` → no output (grep exit=1).

## Deviations from the plan (with reason)
1. B5 (behaviour-neutral on master):
   - The old remote window searches its own place whatever has the focus (`scope_place`, `shown_place`), as `typed_place` does in S4. S10a drops that branch.
   - In that window the panel draws no tag for the window's own place.
   - `place_allows(REPLACE_FILES)` is unchanged and still decides first, with the same notice.
2. The rows store `place` beside `path`, and `FileGroup::at()` builds the `At`. `At` gives no path back outside vr-fs (`on` is for `PlaceFs` only), but the panel and `paths_moved` need the path.
3. Replace in files for a server place is refused, not routed through `PlaceFs`. vr-search's planner and writer work on local paths only, and server replace was never a feature (SEC-R8). So replace writes only through the result's own place (LOCAL), and a server row is never written.
4. `active_workspace_folder`'s explorer branch uses the window place: on master the explorer rows carry no place (S3 is not merged). See the integration points.
5. `folder_label` now sanitizes a server folder's name, including in the old window. This is display-only hardening (SEC-R10); paths with no control characters draw as before.

## Integration points (for the leader's merge)
- S3 (explorer, `Row.place`/`Explorer.place`): in `commands/search.rs::active_workspace_folder`, the explorer branch should check `row.place == app.explorer.place` (or use `row.place`), per the carried note. Today it uses `app.window_place()`.
  - S3's calls `search::in_workspace(app, &row.path)` and `search::open_folder(app, &f, replace)` keep their signatures: the window place, which matches S3's own `row.place != app.explorer.place` filter.
  - S3's explorer move should call `paths_moved` only for the window's rows. `paths_moved` already returns when the results are of another place.
- S10a:
  - Drop the `is_remote()` branches in `scope_place` / `shown_place` / `remote_of` (window link), and the window-place exception in `search_panel::place_tag`.
  - `open_folder` / `in_workspace` / `set_folder` should take the section's place.
  - `open_result`'s `App::open_path` shortcut can go once `open_path` matches place+path (app.rs:932 note from S4).
- app.rs is not touched.

## i18n keys (added to en.toml and vi.toml, table `[search]`)
- `search.not_connected` = "Search: {target} is not connected; nothing was searched" / "Tìm kiếm: {target} chưa kết nối; không tìm gì cả"
- `search.replace_local_only` = "Replace in Project: files of {target} cannot be replaced; open the results to edit them" / "Thay thế trong dự án: không thể thay thế tệp của {target}; hãy mở kết quả để sửa"
- `i18n_tests` ran inside the related set (the `i18n_tests` filter) and was green.

## Out-of-scope issues noticed
- None.

## New states
- `SearchPanel.place`, `Running.place`, `FileGroup.place`: set only when a run is attached (`attach_at`) or a folder scope is set (`set_scope`).
  - A focus change never rewrites them.
  - A place removed while its results are shown: `open_at` finds no `PlaceFs` and answers "not connected"; there is no local fallback.
  - A place that is not connected at start: nothing is walked, and one notice is shown.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| open a file of a place | capabilities.md (S4), place_jobs.rs | reused `place_jobs::open_at` |
| folders of a place | place_jobs.rs | reused `place_jobs::workspace_of` |
| doc's place | commands/file.rs (S4) | reused `commands::file::doc_place` |
| a server place's remote | places.rs (S2) | `places.ssh(id).live().remote` |
| tag text / truncation | ui/tabs.rs `place_tags` (private), ui/orch_board.rs | reused `orch_board::truncate`, `places::NO_TARGET`; tag logic small and local |
| test server | vr_remote::testkit, remote_file_tests fixture | `remote_at` + `RemoteFs` as in S4's `window` |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status --short`: only search.rs, search_panel.rs, search_tests.rs, remote_search_tests.rs, i18n en/vi (brief allows) |
| BASE-2 | pass | plan §1 "results store the At, never re-resolved" → `FileGroup.place`, `Running.place`; §3 rows search.rs:593/597/292/658/791/900/2023, search_panel.rs:17 all routed; deviations 1–5 |
| BASE-3 | pass | batches A/B: each new test red under its mutation (progress [5], [6]) |
| BASE-4 | pass | "Commands run" final block |
| BASE-5 | pass | builds, tests and guard through run-heavy.sh (run1/run2/run3.sh); only single-file reruns direct |
| BASE-6 | pass | comments in English, explaining why; no bug history |
| BASE-9 | pass | SEC-S2: no local walk/write for a server place (`start_at`, `replace_allowed`, `open_tabs`); server text sanitized by place |
| BASE-10 | pass | related set only (named modules) plus remote_guard; no full suite |
| BASE-11 | pass | no stash/checkout/reset |
| BASE-14 | pass | long runs as background tasks, turn ended; no sleep loops |
| BASE-15 | pass | only my background tasks (bqnx0el7c, b0e52p6i3, bwlklg6ff, b6aox7wyh), all finished |
| BASE-16 | pass | Reuse table; capabilities.md S7 line |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | progress lines [1]–[7] |
| BASE-22 | pass | test names follow the file prefixes (`remote_search_` in remote_search_tests) |
| BASE-23 | pass | open paths covered: Enter / `search.next_result` (step_result) both go through `open_match`; old window and LOCAL window plus SSH place both tested |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | `cargo fmt --all --check` → `fmt exit=0`; `cargo clippy --workspace --all-targets -- -D warnings` → `Finished … in 1m 13s`, exit 0 |
| BASE-35 | pass | USER-13 row |
| BASE-38 | pass | `rustfmt --edition 2024` only on the 4 changed .rs files |
| BASE-51 | pass | copies in qa-artifacts/S7/*.pre-mutation; `cmp` → restored-identical (A and B); `git diff \| grep -nE '\|\| true\|&& false'` empty |
| BASE-54 | pass | CARGO_TARGET_DIR=target-s7 in every script |
| COST-1 | pass | = BASE-5 |
| COST-3 | pass | no polling loops; background tasks plus notification |
| COST-8 | pass | edits with the Edit tool only; the mutations made with Edit and undone by cp |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set includes test files naming the search module (context_keys, explorer_menu, find, workspace, place, place_audit) plus remote_file (open_at) |
| COST-13 | pass | scripts in qa-artifacts/S7/ |
| COST-16 | pass | runs write to logs and grep a trimmed summary |
| USER-13 | pass | scope (`scope_place`), routing (`open_result` by `FileGroup.place`) and replace refusal are decided by code; no model involved |
| AC-S2 | pass | `search_tests::result_opens_in_its_place_after_focus_change`, `remote_search_tests::remote_search_ssh_place_searches_its_server_and_opens_there` |
| SEC-S2 | pass | the AC-S2 tests plus `replace_refused_for_results_of_an_ssh_place`, `replace_never_changes_another_places_tab_of_the_same_path`, `remote_search_result_opens_on_the_server_while_a_local_tab_of_its_path_is_focused` |
| B5 | pass | old-window branches (deviation 1); `remote_search_tests` old cases all green; `remote_guard` 11 ok unchanged; `remote_search_result_opens_on_the_server_while_a_local_tab_of_its_path_is_focused` |

n-a: BASE-7 (no commit by me) · BASE-8 (no dependency) · BASE-12 (no other repo) · BASE-13 (no untracked file deleted; target-s7 kept) · BASE-20 (nothing removed; `attach`, `in_workspace`, `set_folder`, `open_folder`, `report_open_error` kept for their callers) · BASE-21 (no secrets in output) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no outside system) · BASE-31 (no containers) · BASE-32 (no Decisions line beyond D125: target-s7 kept with 21 GB free) · BASE-33, BASE-48 (no external state) · BASE-34 (no blocked step) · BASE-36 (single app) · BASE-37, BASE-46 (no runtime defect / qc walk) · BASE-39 (no schema) · BASE-42 (no test settings changed) · BASE-43 (no access rule) · BASE-44 (no fake app) · BASE-45 (AC-S2 is in the plan, not changed) · BASE-47 (no computed value fixed) · BASE-49 (run-heavy usage read from its header) · BASE-50 (not a verifier) · BASE-52, BASE-53 (not applicable to this row) · COST-2 (own tests only) · COST-4 (no suite) · COST-5, COST-7 (no browser) · COST-6 (no audit) · COST-11 (no e2e) · COST-12 (leader rule) · COST-14 (no CI) · COST-15, COST-17 (no goldens/snapshots regenerated) · COST-18 (no full run) · COST-19, COST-20, COST-21 (qc rules) · COST-22 (leader rule)

## Quick pass 1

Worktree team/s7 at 00a68ed (S7 committed, master with S3/S4/S6 merged), CARGO_TARGET_DIR=target-s7.

### Progress
- [1] Read review_S7.md, QC S7, plan notes carried from S3; disk 32 GB free.
- [2] Edits made: deviation 4 (explorer row place), minor 1 (claim released by a deferred open), minor 2 (shared tag text), QC tests adopted.
- [3] run1 (full build + related tests + remote_guard): green.
- [4] Formatting of the new tests fixed with Edit (`rustfmt --check --edition 2024` on the 6 files → exit 0); copies saved.
- [5] run2 red proofs (search.rs put back to the pre-fix code for both items): 2 FAILED; restored from the copy, `cmp` identical.
- [6] run3 guard as written + related tests: green. Nothing left running.

### Files changed (unstaged)
| File | Change |
|---|---|
| crates/vr-ide/src/commands/search.rs | `active_workspace_folder`: explorer branch only for a row with `row.place == app.explorer.place`, root looked up in `row.place` (deviation 4 / carried note). `open_result`: the replace-gate claim is released through `place_jobs::open_at_then`'s `done` when no tab of the row's place came of the open, now or after a queued open (minor 1). New test `gate_tests::a_queued_local_result_open_that_fails_releases_its_replace_claim`. |
| crates/vr-ide/src/place_jobs.rs | New `open_at_then(app, place, path, allow_outside, done)`; `open_at` = `open_at_then` with a no-op `done`. `done(app, opened)` runs on the already-open path, after `finish_open` (now or late) with `opened = find(place, path).is_some()` (a late failure returns `Ok` after reporting, so the tab decides), and is carried through `defer`. Test-only `hold(app, keys)` queues a no-op job on the keys. |
| crates/vr-ide/src/ui/tabs.rs | New `pub(crate) fn place_tag_text(app, place) -> Option<String>` (sanitized target via `search::place_target`, cut to `TAG_WIDTH - 1` + `:`); `place_tags` uses it (minor 2). |
| crates/vr-ide/src/ui/search_panel.rs | `place_tag` keeps its own "when" rule (not the window's place) and calls `tabs::place_tag_text`; its `TAG_WIDTH` copy removed (minor 2). |
| crates/vr-ide/src/explorer_tests.rs | New `workspace_folder_scope_takes_the_explorer_rows_place` (two_places fixture: LOCAL row → `(LOCAL, W)`; SSH section row on the same path → `None`). |
| crates/vr-ide/src/remote_search_tests.rs | QC's 3 tests adopted (no `#[ignore]`, `remote_search_` prefix, top level beside the S7 tests, shared `placed_hits`/`count` helpers): `remote_search_ssh_active_finds_only_server_and_opens_server_file`, `remote_search_replace_on_server_results_refused_once_writes_nothing`, `remote_search_disconnected_ssh_place_one_notice_no_results`. |

QC strace test: the strace proof was external (QC traced the test binary between two marker stats). The adopted test drops the marker stats and keeps every assertion that needs no tracer (one "is not connected; nothing was searched" notice, no groups, not running, panel place = SSH). Zero local reads stays proven by QC's `qa-artifacts/S7/qc/strace_between.txt`, not by plain `cargo test`.

### Commands (scripts and logs in qa-artifacts/S7/qp1/, via run-heavy.sh, CARGO_TARGET_DIR=target-s7)
run1.sh — build, `cargo test -p vr-ide --lib -- search remote_search explorer place`, `--test remote_guard`:
```
    Finished `test` profile [unoptimized + debuginfo] target(s) in 2m 30s
build exit=0
test result: ok. 341 passed; 0 failed; 0 ignored; 0 measured; 2062 filtered out; finished in 8.69s
test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 130.50s
guard-test exit=0
```
run2.sh — red proofs (m1: explorer branch back to `root_in(app.window_place(), &row.path)` without the place filter; m2: `open_result` back to `open_at` releasing only on an immediate `Some(Err)`), made with Edit:
```
test explorer_tests::workspace_folder_scope_takes_the_explorer_rows_place ... FAILED
test commands::search::gate_tests::a_queued_local_result_open_that_fails_releases_its_replace_claim ... FAILED
panicked at crates/vr-ide/src/explorer_tests.rs:2564:5   (SSH row gave Some((LOCAL, W)))
panicked at crates/vr-ide/src/commands/search.rs:2801:9  ("the failed open kept its claim")
test result: FAILED. 0 passed; 2 failed
```
Restore: `cp qp1/search.rs.fixed …/commands/search.rs`, `cmp` search.rs and place_jobs.rs against their copies → `restored-identical`.
run3.sh — `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`, then the related tests again:
```
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 07s
guard exit=0
test result: ok. 341 passed; 0 failed; 0 ignored; 0 measured; 2062 filtered out; finished in 6.17s
```
`git diff | grep -nE '\|\| true|&& false'` → empty (exit 1). Disk after: 39 GB free.

### Reuse
| Need | Reused | Note |
|---|---|---|
| tag text | `search::place_target` + `orch_board::truncate` | one `tabs::place_tag_text` for tab bar and search rows |
| deferred open | `place_jobs::open_at`/`defer`/`finish_open` | extended with `open_at_then` (no second open path) |
| test fixtures | `explorer_tests::two_places`/`cursor_to`, `remote_search_tests::two_places`/`local_tab`/`settle_jobs` | no new fixture |

### Rule compliance (quick pass 1)
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2 | pass | explorer branch scoped by the row's own place (`row.place == app.explorer.place`, `root_in(row.place, …)`), test red before / green after |
| USER-13 "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | pass | scope place and the claim release are decided by code (`active_workspace_folder` filter; `open_at_then`'s `done` from `find(place, path)`); no model, no prompt |
| USER-8 "the team checks for and cleans leftover build output by itself so the disk never fills … heavy commands refuse to start when free space is too low" | pass | disk checked before and after (32 GB → 39 GB free, above 20 GB); target-s7 is the brief's target dir, kept for the leader |
| USER-11 "while away no step may stop on a permission prompt … dedicated Read/Edit/Write tools for files instead of shell edits … the heavy wrapper for builds and tests" | pass | every source and notes edit with Edit/Write; builds/tests only through run-heavy.sh scripts |
| USER-4 "vr-ide stays self-contained — never change other applications or system settings" | pass | no settings or system file touched |
| BASE-10 | pass | related set (search, remote_search, explorer, place) + `--test remote_guard` only |
| BASE-14 | pass | heavy runs as background tasks, turn ended; no polling |
| BASE-15 | pass | only my background tasks (b3xhw07uw, bdi9hn8x6, bo6cudcru), all finished |
| BASE-16 | pass | Reuse table; tag text shared (review minor 2) |
| BASE-19 | pass | progress lines [1]–[6] |
| BASE-22 | pass | adopted QC tests renamed to the `remote_search_` prefix; new tests in their module's style |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard as written exit 0 (run3) |
| BASE-51 | pass | 2 red proofs (run2), restored from copies, `cmp` identical; diff grep empty |
| BASE-54 | pass | CARGO_TARGET_DIR=target-s7 in every script |
| COST-8 | pass | edits and mutations with Edit; restore by `cp` from the copy |
| COST-9 | pass | nothing left running |
| D125 | pass | no account/credential/state store read or listed; run-heavy.sh only executed |

n-a: USER-1/2/3/5/6/7/9/10/12/14 (keys, mockups, away mode, ETA, accounts, cleanup watcher not touched by this pass) · BASE-8 (no dependency) · BASE-20 (nothing removed but the duplicated `TAG_WIDTH`/tag body in search_panel.rs) · COST-4/18 (no full suite).

### Notes for the leader
- `open_at_then`'s `done` is dropped uncalled only when a server worker thread cannot start or stops (`rfile.no_thread` / `rfile.stopped`); the claim is LOCAL-only and LOCAL runs inline, so the gate never hits that path.
- An outside-root link question (`ask_outside`) now releases the claim too (no tab yet); the answer reopens through `open_path`, which claims again via `before_tab_opens`.
- With the carried note applied, an SSH section row gives no workspace-folder scope (None → every folder of the active place) until S10a routes section commands per place.

## Merge check
Head 0331860 (master with S5 and S4b merged). place_jobs.rs holds both changes: S4b sets `v.place = place` in the Save As branch of `finish_save`, and S7 adds `open_at_then`.
- cargo fmt --all --check: pass
- cargo clippy --workspace --all-targets -- -D warnings: pass
- cargo test -p vr-ide --lib: 2400 passed, 0 failed, 13 ignored
- cargo test -p vr-ide --test remote_guard: 11 passed, 0 failed
Logs: .ai-dev-team/workspace/qa-artifacts/S7/merge/ (changed.txt, fmt.log, clippy.log, lib.log, guard.log). No flakes, no fixes, nothing committed.
Result: MERGE_OK
