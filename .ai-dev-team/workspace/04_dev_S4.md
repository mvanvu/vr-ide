# S4 File open/save/jobs and recovery by place; status bar and tab labels per place

## Progress
- start: read brief, plan
- read plan §1–§6, S2 notes, places.rs, place.rs, recovery.rs, event_loop.rs:95–125, app.rs (open_path, add_doc, recheck, recovery_place_of, keep_discarded), commands/file.rs, place_jobs.rs, status_bar.rs:280–300, tabs.rs, remote_file_tests.rs fixture, place_audit MARKED (file.rs guarded 10)
- design: doc's `View.place` routes file.rs; jobs carry PlaceId + `At` keys, fs = `places.fs(place)` (PlaceFs, typed At); recovery entries built per place (one publish of all places' entries); typed paths → active doc's place, else window place in the old remote window, else active_place()
- code: recovery.rs (app_entries/publish_app/write_app, publish_entries), event_loop.rs (draw_frame/finish per place), place_jobs.rs (jobs keyed by At, place per job, PlaceFs of the job's place, open_at/recheck_at/add_doc_at/workspace_of), commands/file.rs (doc_place/on_server/typed_place/resolve_at/new_untitled/open_typed, routing by the document's place, other_tabs_on same place), ui/status_bar.rs (disk flag by doc place), ui/tabs.rs (place tag when places mix; empty bar = active place's folders)
- tests written: recovery::tests::{recovery_same_path_two_places_two_files, recovery_server_buffer_named_with_place_prefix}; remote_file_tests::{same_path_two_places_two_tabs_saves_each_place, remote_file_new_untitled_on_the_server_is_a_server_document, remote_file_tab_label_and_disk_flag_follow_the_tabs_place}; `untitled` helper now uses new_untitled (server document)
- build 1 started in background (target-s4)
- build 1: compiled, no errors/warnings (3m42s); run1.sh (recovery::, remote_file, same_path_two_places) started
- run1: recovery:: 10 passed; remote_file 42 passed; same_path test flaky under load (server save > JOB_WAIT → Pending, quit stays open) → test now settles place jobs before asserting (also after open/Save As)
- run2.sh (mutations m1–m7 + restore/cmp) started in background
- LEFT: check run2.log; run related set (recovery, remote_file, place, remote_, app_tests, status/tabs snapshots, remote_guard integration), rustfmt own files, guard (fmt --check, clippy), capabilities.md row, notes tables, rm -rf target-s4
- run2 (mutations): m1b–m7 red, each restored-identical (cmp); m1 stayed green (same-second counter gave distinct names) → recovery_same_path test now asserts the place prefix in the name; m1c then red, restored-identical, green again
- rustfmt --edition 2024 on the 7 changed files; run3.sh (related lib set, remote_guard, fmt --check, clippy) started in background
- run3 green (below); capabilities.md S4 line; target-s4 removed (`rm -rf`); nothing running

## Files changed (worktree team/s4, nothing staged)
- crates/vr-ide/src/recovery.rs: `Entry::in_place(d, Option<&Workspace>, prefix)`; `RecoveryState::publish_entries`; `app_entries(app, modified_only)` (prefix per place via `App::recovery_place_of`, folders via `place_jobs::workspace_of`), `publish_app`, `write_app`; 2 tests
- crates/vr-ide/src/event_loop.rs: `draw_frame` → `recovery::publish_app`; `finish` → `recovery::write_app` (one publish of every place's buffers; calling `publish_at` once per place would replace the earlier place's entries)
- crates/vr-ide/src/place_jobs.rs: `PlaceJob.keys: Vec<At>`; `run_on(place, …)` (LOCAL at once, a server place on a thread); `run`/`run_paths` keep their signatures (explorer, S3) and use `window_place()`; every file job (open, save, Save As, replace, change question, reload, recheck) takes its place from the document (`View.place`) or the call, uses `places.fs(place)` (`PlaceFs`, typed `At`, `PlaceSave`), `connected(app, place)`; `find(app, place, path)`; `conflict_path` per place; `open_at`, `recheck_at`, `add_doc_at` (another place's tab: no local recent entry, no window watch), `workspace_of`; rewatch/note_written only for the window's place; the outside-link question only for the window's place
- crates/vr-ide/src/commands/file.rs: `doc_place`, `on_server`, `typed_place`, `resolve_at`, `new_untitled`, `open_typed`, `after_local_write`; every `is_remote()` route → the document's place; `other_tabs_on` same place only; config_file_changed only after a LOCAL write; 10 `place: guarded` markers kept (text "server document")
- crates/vr-ide/src/ui/status_bar.rs: changed/deleted flag text by the active doc's place
- crates/vr-ide/src/ui/tabs.rs: `place_tag` (`<target>:` before an SSH tab's name only while file tabs of more than one place are open); empty bar label = active place's folders
- crates/vr-ide/src/remote_file_tests.rs: `untitled` helper uses `new_untitled` (server document); 3 tests + `local_tab`, `row` helpers
- .ai-dev-team/capabilities.md: one S4 line

## Tests added
- recovery::tests::recovery_same_path_two_places_two_files (SEC-S2, B1)
- recovery::tests::recovery_server_buffer_named_with_place_prefix (SEC-S2, B1)
- remote_file_tests::same_path_two_places_two_tabs_saves_each_place (AC-S2, SEC-S2: two tabs, Open File by place, Save All with focus on the other place, plain saves, Save As not blocked by another place's modified tab)
- remote_file_tests::remote_file_new_untitled_on_the_server_is_a_server_document (leader item: server untitled; LOCAL untitled refused by the server PlaceFs, SEC-S1)
- remote_file_tests::remote_file_tab_label_and_disk_flag_follow_the_tabs_place (tabs.rs / status_bar.rs)

## Commands run (CARGO_TARGET_DIR=target-s4, heavy via run-heavy.sh; scripts qa-artifacts/S4/run{1,2,3}.sh, logs beside)
- build: `cargo test -p vr-ide --lib --no-run` → `Finished test profile … in 3m 42s`, no warnings
- run1: `recovery::` → `ok. 10 passed`; `remote_file` → `ok. 42 passed`; `same_path_two_places` → FAILED once at :1285 (`Save a.txt: waiting for the server…`: a save slower than JOB_WAIT under load); fixed in the test by settling place jobs; 3 reruns green
- red proofs (copies `qa-artifacts/S4/*.m*.pre-mutation`, cp back, `cmp` → restored-identical for all):
  - m1 recovery prefix of the window for all → recovery_same_path… stayed green (counter) → assertion strengthened; m1c → `recovery_same_path_two_places_two_files … panicked at recovery.rs:714`
  - m1b same → `recovery_server_buffer_named_with_place_prefix` FAILED
  - m2 find by path on any place → `same_path_two_places_two_tabs_saves_each_place` FAILED (:1269, one tab only)
  - m3 other_tabs_on ignores place → same test FAILED (:1322, Save As refused)
  - m4 save routes by window → same test FAILED (:1288)
  - m5 untitled always LOCAL → `remote_file_new_untitled_on_the_server_is_a_server_document` FAILED (:1346)
  - m6 status flag by window → `remote_file_tab_label_and_disk_flag_follow_the_tabs_place` FAILED (:1399)
  - m7 no place tag → same FAILED (:1389)
- final (run3):
  - `cargo test -p vr-ide --lib -- recovery remote_ place app_tests ai_ dialog_tests empty_workspace_tests git_tests mode_tests search_tests syntax_tests terminal_tests ui::tests:: window_frontend_tests workspace_ui_tests explorer` → `test result: ok. 1179 passed; 0 failed; 5 ignored; … finished in 19.36s`
  - `cargo test -p vr-ide --test remote_guard` → `test result: ok. 11 passed; 0 failed; … finished in 193.44s` (file unchanged)
  - `cargo fmt --all --check` → `fmt exit=0`
  - `cargo clippy --workspace --all-targets -- -D warnings` → `Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 1m 21s`, `clippy exit=0`

## Deviations from the plan (with reason)
1. B5 behaviour-neutral: `typed_place` returns the old remote window's place while `is_remote()` (S10a drops that branch) — otherwise a LOCAL-focused terminal in the old window would make Open File read the local disk. `place_allows` and the fence untouched.
2. Recovery: one publish of every place's entries (`publish_app`) instead of "publish_at once per place" — `publish_at` replaces the stored entries, so per-place calls would keep only the last place.
3. A tab of a place other than the window's gets no watch yet (`add_doc_at`): `watcher_of` returns no watcher for such a place before S10a, and `App::add_doc` would put a server path in the local recent list.
4. Tab place tag shows only on SSH tabs (no `local:` word), so no new i18n key.
5. No `file.new` command was added (no command exists today; the row asks for the server-side untitled document): `commands::file::new_untitled(app)` is the entry point for it.

## Integration points (app.rs not edited, per brief)
- app.rs:932 `open_path`: finds a tab by path on any place and routes by `is_remote()` → should find by `(View.place, path)` and call `place_jobs::open_at` for a server place.
- app.rs:973 `add_doc`: stamps `window_place()`; should take the place (and skip `remember_recent` for a non-LOCAL place); then `place_jobs::add_doc_at` can call it for every place.
- app.rs:1023 `rewatch`: uses `ws_watcher()`; should take the place (`watcher_of(place)`); S4 calls it only for the window's place.
- app.rs:1597 `keep_discarded`: passes `&self.workspace` for every place → use `crate::place_jobs::workspace_of(self, *place)` (root names of LOCAL buffers in the old remote window).
- app.rs:2101 `recheck`: finds the doc by path on any place → should take the watch event's place and call `place_jobs::recheck_at(place, …)`.
- commands/dialog.rs `DialogAction::OpenOutside(PathBuf)`: carries no place; S4 asks it only for the window's place.
- commands/explorer.rs `note_written(app, path)` (S3): S4 calls it only for writes on the window's place; with sections it should take an `At`.
- place_jobs `shown()` uses `app.display_path` (window folders) for every place: display only.
- Search results opening through `file.open` (S7) should call `place_jobs::open_at` with the row's place.

## i18n keys
- none

## Out-of-scope issues noticed
- none beyond the integration points

## New states
- `PlaceJob.keys` are `At`s: the same path of two places never orders one place's job behind the other's. A job whose place has no file system any more (gone/disconnected) answers `NotConnected` ("not saved, disconnected"), no I/O.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| place-checked file calls | capabilities.md (S1), vr-fs `PlaceFs` | reused `PlaceFs::{open_doc, save_doc(PlaceSave), seen, check_doc, is_dir}` |
| place prefix / place's folders | app.rs `recovery_place_of` (S2), places.rs `SshWorkspace.ws` | reused; `workspace_of` added |
| test window with server + decoy | remote_file_tests `window`, `settle`, `snapshot` | reused |
| SSH place in a unit test | places.rs `test_add` | reused |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only row files + capabilities.md; `git status` shows the 7 row files |
| BASE-2 | pass | plan §1/§2/§3 rows followed; deviations 1–5 with reasons |
| BASE-3 | pass | tests with the code; red by m1b–m7, m1c |
| BASE-4 | pass | real trimmed output above |
| BASE-5 | pass | builds/runs via run-heavy.sh; single-test reruns direct |
| BASE-9 | pass | SEC-S1/S2 rows |
| BASE-10 | pass | related set = modules naming the changed files (grep) + remote_guard |
| BASE-11 | pass | no checkout/restore/stash/reset |
| BASE-14 | pass | long runs as background tasks, turn ended, no polling |
| BASE-15 | pass | nothing killed; nothing left running |
| BASE-16 | pass | Reuse table; capabilities.md line |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents |
| BASE-19 | pass | notes from the start, progress lines |
| BASE-22 | pass | plan-named tests exact; others `remote_file_` prefix |
| BASE-23 | pass | save: Save All, ctrl+s, Save As; open: Open File, open_remote |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | `cargo fmt --all --check` exit 0; `cargo clippy --workspace --all-targets -- -D warnings` exit 0 |
| BASE-35 | pass | English code/comments, no attribution |
| BASE-38 | pass | rustfmt only on the 7 changed files |
| BASE-46 | pass | final runs on final code (after all restores) |
| BASE-51 | pass | m1–m7, m1c from copies, cp back, `cmp` restored-identical |
| BASE-54 | pass | target-s4 only, removed |
| COST-1 | pass | run-heavy.sh |
| COST-3 | pass | no polling loops |
| COST-4 | pass | no full suite |
| COST-5 | pass | target-s4 removed |
| COST-8 | pass (note) | Edit tool for code; one `sed -i` one-liner widening a test Rect (remote_file_tests.rs) — noted; mutations by perl in run2.sh from copies |
| COST-9 | pass | nothing left running |
| COST-10 | pass | test files naming changed files included |
| COST-13 | pass | scripts/logs/copies in qa-artifacts/S4 |
| COST-16 | pass | notes kept current per the leader's message |
| COST-22 | pass | build dir removed |
| USER-13 | pass | place of every file action decided by code (`doc_place`, `typed_place`); nothing asks user/model |
| AC-S2 | pass | `same_path_two_places_two_tabs_saves_each_place` green; red under m2/m3/m4 |
| SEC-S1 | pass | jobs use `places.fs(place)` with `At` + `PlaceSave` (backing check); LOCAL untitled refused by the server PlaceFs (`remote_file_new_untitled_on_the_server_is_a_server_document`); remote_guard 11/11 |
| SEC-S2 | pass | recovery tests (red m1b/m1c), find/other_tabs by place (red m2/m3) |
| B1 (review_S0) | pass | event_loop publishes/writes per place (`publish_app`/`write_app`); recovery tests |
| B2 (review_S0) | pass | server docs only through PlaceFs/`Backing::External`; untitled server doc External; `config_file_changed` after LOCAL writes only |
| B5 (review_S0) | pass | `place_allows`, fence untouched; remote_guard 11/11, place_tests green; old window routes unchanged |

n-a: BASE-6, BASE-8 (no deps) · BASE-7 (no commit) · BASE-12, 13, 29, 31, 33, 36, 40, 41, 43, 49, 50 (no other repo, shared env, browser, container, deploy, outward write, credentials) · BASE-20 (nothing removed) · BASE-21 (no secrets) · BASE-26 (no rewrite) · BASE-27, 30 (no shared data) · BASE-28 (no third-party code) · BASE-32 (no product decision) · BASE-34 (no blocked step) · BASE-37 (not a runtime defect) · BASE-39 (no schema) · BASE-42 (no new runner) · BASE-44 (fixture covers the cases) · BASE-45 · BASE-47 · BASE-48 · COST-2, 6, 7, 11, 12, 14, 15, 17, 18–21 (no audit, pages, e2e, requests, CI, goldens, full run)

## Quick pass 1 (review_S4 minors 1-3, D128, B5)
### Progress
- read review_S4, D128, file.rs/place_jobs.rs/tabs.rs/ui/mod.rs/remote_file_tests.rs; copies in qa-artifacts/S4/qp/ (file.rs, place_jobs.rs, tabs.rs, mod.rs, remote_file_tests.rs)
- red tests written (remote_file_old_window_untitled_local_tab_saves_as_through_the_server, remote_file_server_job_never_delays_a_local_job_on_the_same_path, ui::tests::render_tabs_long_place_tag); red run started
- red: render_tabs_long_place_tag FAILED (no snapshot), old_window_untitled FAILED at doc_place PlaceId(0) vs PlaceId(1); server_job_never_delays ok (red by mutation later). Fixes applied: file.rs doc_place, tabs.rs place_tags+TAG_WIDTH
- green: 3/3 new tests ok (qp/green2.log); snapshot .snap.new accepted by mv; test 1 corrected to master behaviour (server writes n.txt). Copies *.green taken for mutations
- mut1 (m-qp1 doc_place branch off, m-qp2 shares path-only, m-qp3 TAG_WIDTH 1000): all 3 FAILED (qp/mut1.log); place_jobs.rs, tabs.rs cp back + cmp restored-identical
- mut2 (m-qp1 + test without doc_place asserts): FAILED at remote_file_tests.rs:1445 'the Save As prompt again' (server folder not asked); file.rs, remote_file_tests.rs cp back + cmp restored-identical
- final run qp/run.sh → qp/run.log; rustfmt (edition 2024) on remote_file_tests.rs only; reruns below

### Findings
1. [minor, B5] fixed — `commands/file.rs` `doc_place`: in the old remote window (`is_remote()`) a LOCAL-place tab without a file (`/keys`, AI diff, untitled; `View.place` LOCAL by default) returns `window_place()`, so `on_server`, `resolve_at`, `is_own_path`, recovery, `place_of` and the tab tag all take the server route as on master. LOCAL tabs with a file (the mixed-window model in tests) are unchanged. Comment on `location()` corrected ("LOCAL-place documents only"). Coverage restored: `remote_file_old_window_untitled_local_tab_saves_as_through_the_server`, with the old `/keys` helper restored as `local_untitled` (no title / `DIFF_TITLE`). A server-only folder `d` is refused by name (only the server was asked). A decoy-only folder `n.txt` is never looked at, and Save As writes the server's `n.txt` (the master behaviour); the decoy is unchanged.
2. [minor] fixed (test) — `remote_file_server_job_never_delays_a_local_job_on_the_same_path`: a server save on `a.txt` is held (cut link, pending 1). `place_jobs::open_at(LOCAL, a.txt)` opens the decoy at once (`Some(Ok)`), and its save writes this disk while the server save still waits. After heal the server gets only its own bytes. Deviation: a LOCAL *save* never goes through place jobs, so a path-only key could not delay it. The red proof therefore uses the LOCAL *open*, which is a LOCAL place job keyed by `At`.
3. [minor, D128] fixed — `ui/tabs.rs`: `place_tags(app)` computes every tab's tag in one pass. The window is mixed when the file-tab places hold more than one value, which is the same rule as before. `positions`/`render` call it once per call (linear); `close_offset` calls it once more. The tag is `TAG_WIDTH` = 16 cells including `:`; the target is cut to 15 cells by display width (reused `ui::orch_board::truncate`, so wide characters are safe) after `safe_text::sanitize`. Snapshot `ui/snapshots/vr_ide__ui__tests__render_tabs_long_place_tag_80x24.snap` (new, accepted from `.snap.new` by `mv`): `" a.txt x  deploy@build-r…: second.rs x  用户@漢字漢字…: third.md x"`.

### Files changed (this pass)
- crates/vr-ide/src/commands/file.rs (`doc_place`, `location` comment)
- crates/vr-ide/src/ui/tabs.rs (`TAG_WIDTH`, `place_tags`, `label`/`label_width` take the tag)
- crates/vr-ide/src/remote_file_tests.rs (helper `local_untitled`, 2 tests)
- crates/vr-ide/src/ui/mod.rs (test `render_tabs_long_place_tag`)
- crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_tabs_long_place_tag_80x24.snap (new)

### Commands (CARGO_TARGET_DIR=target-s4, kept per D125; logs in qa-artifacts/S4/qp/)
- red (before the fix, qp/red.log): `render_tabs_long_place_tag` FAILED (snapshot); `old_window_untitled…` FAILED at :1437 `left: PlaceId(0) right: PlaceId(1)`; `server_job_never_delays…` ok (a test added after its code; red by mutation)
- green (qp/green2.log): `test result: ok. 3 passed; 0 failed`
- mutations, from the `*.green` copies, made with Edit, then cp back + `cmp` → restored-identical:
  - mut1 (qp/mut1.log): m-qp1 doc_place branch off → `old_window_untitled` FAILED (:1437); m-qp2 `PlaceJob::shares` compares paths only → `server_job_never_delays` FAILED (`Open a.txt: waits for the earlier server call on this file`); m-qp3 TAG_WIDTH 1000 → `render_tabs_long_place_tag` FAILED (snapshot)
  - mut2 (qp/mut2.log): m-qp1 + the test without its doc_place asserts → FAILED at :1445 `the Save As prompt again` (the server folder was never asked)
- final (qp/run.log):
  - related lib `cargo test -p vr-ide --lib -- recovery remote_ place app_tests ai_ dialog_tests empty_workspace_tests git_tests mode_tests search_tests syntax_tests terminal_tests ui::tests:: window_frontend_tests workspace_ui_tests explorer` → `1181 passed; 1 failed; 5 ignored`. The one failure: `not mine: crates/vr-ide/src/ai_away_tests.rs — panicked at ai_away_tests.rs:729:5` (file unchanged by S4, run under load with the S6 guard in the other slot); rerun once alone → `ok`
  - `cargo test -p vr-ide --test remote_guard` → `test result: ok. 11 passed; 0 failed`
  - `cargo fmt --all --check` → first run exit 1 (my new test lines); `rustfmt --edition 2024 crates/vr-ide/src/remote_file_tests.rs` → `fmt exit=0`
  - after fmt: the 3 tests (2 new + the ai_away rerun) → `ok. 3 passed`; `cargo clippy --workspace --all-targets -- -D warnings` → `Finished … clippy exit=0`

### Rule compliance (quick pass 1)
| Rule | Status | Evidence |
|---|---|---|
| B5 | pass | `doc_place` old-window branch; `remote_file_old_window_untitled_local_tab_saves_as_through_the_server` (red mut1, mut2); remote_guard 11/11 |
| D128 | pass | `TAG_WIDTH`=16 incl. `:`, display-width cut; snapshot `render_tabs_long_place_tag_80x24` (red mut3) |
| BASE-1 | pass | only the finding files + their tests/snapshot |
| BASE-2 | pass | each change only where the finding says; deviation for item 2 noted |
| BASE-3 | pass | tests first: red.log (items 1, 3), mutation for item 2 |
| BASE-4 | pass | real output above |
| BASE-5 | pass | heavy runs through run-heavy.sh |
| BASE-10 | pass | related set + remote_guard as in run3 |
| BASE-11 | pass | no checkout/restore/stash |
| BASE-14 | pass | final run as a background task, no polling |
| BASE-15 | pass | nothing killed |
| BASE-16 | pass | reused `orch_board::truncate`, the old `/keys` helper shape |
| BASE-19 | pass | progress lines above |
| BASE-22 | pass | `remote_file_` prefix; `render_tabs_*` beside `render_tabs_modified` |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard exactly as written: fmt exit 0, clippy exit 0 |
| BASE-35 | pass | English, why-comments |
| BASE-38 | pass | rustfmt on remote_file_tests.rs only |
| BASE-46 | pass | final fmt/clippy/tests on the final code (after restores and rustfmt) |
| BASE-51 | pass | mut1/mut2 from `qp/*.green` copies, cp back, `cmp` restored-identical |
| BASE-54 | pass | target-s4 only, kept (D125) |
| COST-1 | pass | run-heavy.sh |
| COST-3 | pass | no polling |
| COST-4 | pass | no full suite |
| COST-8 | pass (note) | code by Edit; snapshot accepted by `mv` of insta's `.snap.new`; rustfmt on one file |
| COST-9 | pass | nothing left running |
| COST-10 | pass | test files naming the changed files included (remote_file_tests, ui::tests) |
| COST-13 | pass | logs/copies/script in qa-artifacts/S4/qp |
| USER-13 | pass | place decided by code (`doc_place`) |
n-a: everything else as in the S4 table (no deps, commits, shared data, browser, schema).
