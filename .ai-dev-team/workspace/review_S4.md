# Review S4 — file open/save/jobs and recovery by the document's place; status bar and tab labels

Scope: worktree `.claude/worktrees/s4` (team/s4 at 4b59144, uncommitted), `git diff` of the 7 row files (no untracked source files). Notes `04_dev_S4.md`. Tools: Read, Bash (read-only git/grep/sed), Write (this file only).

Verdict: **APPROVED** (no blocker/major; 3 minor findings for the leader to schedule).

## Findings

[minor] crates/vr-ide/src/commands/file.rs:62 (`doc_place`), :353, :565 — B5: generated tabs of the old remote window now go down the LOCAL branch
Scenario: old remote window, `/keys` or AI-diff tab active (created after `become_remote`, so `View.place` = LOCAL by `View::default`). Save As → type `foo` → `resolve_at(LOCAL)` gets no folders (`workspace_of(LOCAL)` = None in a remote window) and keeps `foo` relative → `target.is_dir()` (:353, unfenced std stat against the process cwd), `is_own_path` → `location()` canonicalize (:565, comment still says "local window only"). The write is still refused (`read_only`, and `DiskVersion::of_path`/`save_as` go through the fence), so nothing is written and no data is lost. On master the same Save As went to the server job. So the old remote window does not behave exactly as before, and the `place: guarded (a server document returned above)` markers are wrong for these tabs. The `untitled` test helper (remote_file_tests.rs:659) used to model exactly this tab ("as `/keys` makes one"). It now makes a server document, so no test covers the case any more.
Fix: until S10a, make `on_server` return `!doc_place(app,i).is_local() || app.is_remote()` (or have `doc_place` return `window_place()` for a titled tab). Keep one old-window test with a LOCAL-place untitled tab, which proves Save As goes to the server or is refused, with no local stat.

[minor] crates/vr-ide/src/place_jobs.rs:109/126 — no test proves the `At` keying of jobs
Scenario: mutating `shares`/`blocked` to compare only `path` (ignoring the place) breaks no test: m2 covers `find`, not keys. A regression would queue one place's save behind another place's job on the same path. That costs latency only, but nothing guards the M2 claim "keyed by At".
Fix: add a test with a blocked server job on `/p/a.txt` (cut link) in which a LOCAL save of `/p/a.txt` runs at once (`pending == 1`, local file written). Prove it red by dropping the place from `At::starts_with`'s use.

[minor] crates/vr-ide/src/ui/tabs.rs:28-45 — place tag has no length cap
Scenario: mixed window (after S10a), target `deploy@build-runner-eu-west-1.corp.example.internal` → every server tab grows by about 55 columns. Three server tabs fill a 120-column bar, and the tab bar scrolls the active tab off the others. Because `positions` and `label_width` call `place_tag` for every tab, and `place_tag` loops over all tabs, the work is O(n²) per frame/hit. That is fine at tens of tabs.
Fix: cut the tag to about 16 columns with `…` (keep the `:`). Fix options and their cost: cap the tag only (one line), or show the tag only on the active tab (changes the scan). The user decides; this is not reachable on master (one place per window).

## Checked, no finding
- Every object command routes by the document's place: save (:151), Save All (quit → `save_doc`), close (:680), reload (:856), Save As (:313/:348), Replace (:442 + place_jobs `answer_replace` by `place_of`), Keep mine (:789, remote one via `answer_change` → `start_save` → `place_of`). Remaining window-routed paths (`app.rs` `open_path`/`recheck`/`keep_discarded`/`rewatch`, `DialogAction::OpenOutside`, `open_remote`/`recheck_remote`/`files_changed`) only reach the window's place. On master, a window has LOCAL plus at most the window place (`Places::insert` is only called from `map_window_place`), and `become_remote` re-stamps every view. So none of the integration points opens a data-loss path on master. They do become live with S10a, as listed in the notes.
- Recovery: `app_entries` builds one entry per modified doc with its own prefix and folders, and `publish_entries` is called once. Every place's entries are present, and `write_entries` creates files with `create_new` plus a counter, so two buffers of the same path (same or different place) never overwrite each other. Old-window output is the same (`recovery_place_of(window)` = old prefix, `workspace_of(window)` = `app.workspace`). No restore-to-tab path exists (recovery only writes files), so "restore to the right place" means the file name carries the place. That holds.
- Jobs: place fixed at start (`open_at`/`start_save`/`ask_change`/`reload_remote`/`recheck_at` capture `place` and the `PlaceFs` before the thread starts, and deferred closures carry `place`). A gone place gives `NotConnected`, the tab stays modified, and there is no I/O. The shadow is `Backing::External` and is checked by `PlaceFs::fits`/`doc_path`.
- `config_file_changed` is only called from `after_local_write`, which is reached from `save_doc`/`keep_mine`/`save_as_doc` after the server branch returned. `finish_save` never calls it.
- Server untitled: `new_untitled` → External doc, `path=None`, view place = typed place. Save As goes to that place's job (test). It has no command caller yet (deviation 5). The row's "new file on the server" therefore has an entry point but no user-facing trigger: the leader should name the row that wires it.
- SEC-S8: the tag uses `SshWorkspace.target` (validated target or `NO_TARGET`), passed through `safe_text::sanitize`.

## Rule check S4
| Rule | Result | Evidence |
|---|---|---|
| Object commands use the object's place | pass | file.rs `on_server(app,i)` at every former `is_remote()` branch; place_jobs `place_of`; `other_tabs_on` same place (red m3) |
| Typed paths | pass | `typed_place`/`resolve_at`/`open_typed`; Save As resolves against the doc's place |
| Recovery per place, one publish | pass | recovery.rs:70-104; event_loop.rs:106/119; tests red m1b/m1c (run2.log) |
| Recovery restore to right place | pass | name carries the place prefix; no tab-restore path exists |
| config_file_changed LOCAL only | pass | file.rs `after_local_write` call sites |
| place_jobs keyed by At, place fixed at start | pass | place_jobs.rs:109, 215, 498, 723; keys untested (minor 2) |
| Server-side untitled | pass | file.rs:108; test `remote_file_new_untitled_on_the_server_is_a_server_document` (red m5); no command caller yet |
| B5 behaviour-neutral on master | pass (minor 1) | old window: `typed_place`, `run`, `connected`, `recovery_place_of`, `add_doc_at` unchanged; exception: read-only generated tabs now stat locally on Save As, no write |
| B1 / B2 (review_S0) | pass | event_loop per-place publish; `config_file_changed` not on server writes; `same_path_two_places_two_tabs_saves_each_place` (Save All with focus on other place) |
| SEC-S1 | pass | jobs via `places.fs(place)` + `At` + `PlaceSave`; remote_guard 11/11 (run3) |
| SEC-S2 | pass | find/recovery/other_tabs by place; m1c, m2, m3 red |
| SEC-S8 | pass | tabs.rs:43 validated target + sanitize |
| BASE-51 | pass | run2.log: m1b–m7 and m1c FAILED, each "restored-identical"; m1 green → assertion strengthened |
| USER-13 | pass | place decided by code (`doc_place`, `typed_place`); nothing asked |
| Design QA (tab label) | n-o | no rendered sheet; label checked from the TestBuffer row in `remote_file_tab_label_and_disk_flag_follow_the_tabs_place`; needs a mixed window (S10a) to capture |

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/commands/file.rs | read |
| crates/vr-ide/src/event_loop.rs | read |
| crates/vr-ide/src/place_jobs.rs | read |
| crates/vr-ide/src/recovery.rs | read |
| crates/vr-ide/src/remote_file_tests.rs | read |
| crates/vr-ide/src/ui/status_bar.rs | read |
| crates/vr-ide/src/ui/tabs.rs | read |

## Re-check quick pass 1

Diff read: commands/file.rs (`doc_place`, `location` comment), ui/tabs.rs, ui/mod.rs (`render_tabs_long_place_tag`), remote_file_tests.rs (`local_untitled` and 2 tests), new snapshot `ui/snapshots/vr_ide__ui__tests__render_tabs_long_place_tag_80x24.snap`. Logs: qp/red.log, mut1.log, mut2.log. `cmp` of the `*.green` copies against the worktree: file.rs, place_jobs.rs and tabs.rs are identical.

| Finding | Status | Evidence |
|---|---|---|
| 1 B5 generated or untitled LOCAL tab in the old remote window | fixed | file.rs:65-75: a LOCAL tab with `path == None` while `is_remote()` → `window_place()`. So `on_server`, `resolve_at`, `is_own_path`, recovery prefix and `place_tags` all take the master route. A LOCAL tab with a file is unchanged; on master that case does not exist, because `become_remote` re-stamps every view. The test `remote_file_old_window_untitled_local_tab_saves_as_through_the_server` checks two things. First, a folder that exists only on the server is refused by the server ("is a folder"). Second, a folder that exists only on this disk is never statted, the server's `n.txt` is written, and the local tree snapshot is unchanged. Red: mut1 :1437, and mut2 without the `doc_place` asserts fails at :1445, so the behaviour assertion bites on its own. |
| 2 At-keyed jobs untested | fixed (deviation accepted) | `remote_file_server_job_never_delays_a_local_job_on_the_same_path`. Mutation m-qp2 (`shares` compares paths only) → FAILED ("waits for the earlier server call"). Deviation judged sound: LOCAL saves never enter place jobs, so the only LOCAL job that can be keyed against a server job is `open_at(LOCAL)`. That route is test-only on master (`open_typed` uses `open_path` for LOCAL), but it exercises the same `blocked`/`shares` code that two SSH places will use after S10a. The mutation proves that code is place-aware, which is what the finding asked for. |
| 3 tag length / O(n²) | fixed | `TAG_WIDTH` = 16 cells including `:`. The target is passed through `sanitize`, then cut by display width with `orch_board::truncate(…, 15)`: `deploy@build-r…:` = 16 cells and `用户@漢字漢字…:` = 15 cells (wide characters are not split). `place_tags` makes one pass; `positions` and `render` call it once and `close_offset` once more, so the work is linear. Snapshot row: `" a.txt x  deploy@build-r…: second.rs x  用户@漢字漢字…: third.md x"`. It fits 80 columns, and the mixed rule (more than one distinct file-tab place) is unchanged. Red: m-qp3 (`TAG_WIDTH` 1000) → snapshot FAILED. |

New issues: none. Design QA of the tab label from the 80×24 snapshot passes: the tag is dim, a space separates it from the name, the close `x` positions follow the same `label_width`, and nothing is clipped.

Verdict: **APPROVED**.
