# Review S7 — Search per place

Verdict: **APPROVED** (2 minor findings, no blocker/major; security: no finding at medium or above)

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/commands/search.rs | read (whole diff; callers `App::open_path`, `before_tab_opens`/`ReplaceGate`, `place_jobs::open_at`/`add_doc_at`, `active_place`, `clear_results`, `request_preview`, the key handler followed) |
| crates/vr-ide/src/ui/search_panel.rs | read (compared with `ui/tabs.rs::place_tags`, `orch_board::truncate`) |
| crates/vr-ide/src/search_tests.rs | read (5 new tests) |
| crates/vr-ide/src/remote_search_tests.rs | read (fixture + 2 new tests) |
| crates/vr-ide/src/i18n/en.toml, vi.toml | read (2 keys each) |
| target-s7/ | skipped — build output |

## Findings

[minor] crates/vr-ide/src/commands/search.rs:581-596 — replace-gate claim kept when a deferred LOCAL open later fails
Scenario: a project replace is applying; the first tab on path P is an SSH tab, so a LOCAL result for P goes through `before_tab_opens` + `place_jobs::open_at`. If `open_at` returns `None` (deferred behind a blocked key) and the read then fails, `gate.open_failed` is never called, so the worker skips P and reports "opened in a tab during the replace; not replaced" although no tab opened. No data is lost (the file is left alone and the row says so), but the result is wrong.
Fix: pass the claim into the deferred completion (or release it in `finish_open`'s error path for LOCAL), or drop the shortcut once S10a makes `open_path` place-aware.

[minor] crates/vr-ide/src/ui/search_panel.rs:793-802 — tag text logic duplicated from `ui/tabs.rs:46-55` (BASE-16)
Scenario: both build `<sanitized target, cut to 15>:` from `places.ssh(id).target` / `NO_TARGET`; a future change to the tag (width, fallback) made in one place leaves tab tags and search tags different.
Fix: one `pub(crate) fn place_tag_text(app, place) -> Option<String>` (e.g. in `places.rs` or `ui/safe_text`) used by both; each caller keeps its own "when to tag" rule.

## Deviations judged
1. B5 old remote window searches its own place, no tag, `place_allows(REPLACE_FILES)` first — accepted (matches S4 `typed_place`; `show`/`build_preview`/`apply` keep the place-table check before `replace_allowed`).
2. `FileGroup.place` beside `path` with `at()` — accepted (the panel and `paths_moved` need the path; rows are never re-resolved through the focus).
3. Server replace refused, not routed through `PlaceFs` — accepted: refusal is code-decided (`replace_allowed`), checked in `show`, `build_preview` and `apply`; the planner filters to LOCAL groups and `open_tabs` to LOCAL tabs, so neither a server row nor a server tab is ever written or canonicalized on this disk.
4. `active_workspace_folder` explorer branch on the window place — accepted until S3 merges; the leader must apply the carried note (`row.place == app.explorer.place`) at the S3/S7 merge.
5. `folder_label` sanitizes server folder names — accepted (display only).

Integration points (S3, S10a) in the notes are correct and complete for what the diff touches.

## Rule check S7
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2 rows keep their place | pass | `FileGroup.place` set from `Running.place` in `drain` (search.rs:946-971); `attach_at` fixes `SearchPanel.place`; a focus change rewrites neither |
| SEC-S2 running search keeps its place | pass | `drain` uses `run.place`; Esc cancels by `run.place` (search.rs:2285) |
| SEC-S2 panel keeps its place | pass | `render_list` uses `app.search.place`; `roots_changed`/`paths_moved` return for another place |
| SEC-S2 open goes to the row's place, no other place's same-path tab reused | pass | `open_result` + `tab_of` (search.rs:556-597): `open_path` only when the first same-path tab is the row's place; selection only on the row's own tab; tests `result_opens_in_its_place_after_focus_change`, `remote_search_ssh_place_searches_its_server_and_opens_there`, `remote_search_result_opens_on_the_server_while_a_local_tab_of_its_path_is_focused` |
| Replace never writes outside LOCAL, never edits a server tab | pass | `replace_allowed` in `show`/`build_preview`/`apply`; LOCAL-only `paths` (search.rs:1641) and `open_tabs` filter (search.rs:615); tests `replace_refused_for_results_of_an_ssh_place`, `replace_never_changes_another_places_tab_of_the_same_path` |
| Not-connected SSH place never searched on the local disk | pass | `start_at`: LOCAL → `search_roots`, else `remote_of` or refuse with `search.not_connected` (search.rs:695-711); test asserts no local result |
| B5 | pass | `scope_place`/`shown_place` return `window_place()` when `is_remote()`; `place_tag` none for window place; `place_allows` evaluated first |
| SEC-S8 tag (validated target, sanitized, 16 cells) | pass | `place_target` → `safe_text::sanitize(ssh.target)`; `truncate(…, 15)` + `:` = 16 cells, width-aware; dim style; same format as S4 tab tags |
| USER-13 | pass | scope, routing and replace refusal decided in code; no model involved |
| BASE-51 red proofs (6) | pass | run2A.log: 5 FAILED (m1, m3, m5), run2B.log: 4 FAILED (m2, m4, m6); pre-mutation copies differ from the current file only by the later rustfmt line wrap at search.rs:1211 |
| No test/assert removed or weakened | pass | `git diff master -- '*tests*' \| grep '^-[^-]'` → empty |
| `\|\| true` / `&& false` | pass | `git diff \| grep -nE` → empty |
| i18n en + vi | pass | `search.not_connected`, `search.replace_local_only` in both files |
| BASE-16 reuse | pass (minor finding) | reuses `open_at`, `workspace_of`, `doc_place`; tag text duplicated (finding 2) |
| BASE-4/25 evidence | pass | run1/run3 logs; fmt, clippy exit 0; 3 unrelated load failures rerun green |
| Design QA (panel tag) | pass | `bob@devbox: f.txt` drawn dim before the file name, none for LOCAL / old window; clipped by `put` at `text_end` |
