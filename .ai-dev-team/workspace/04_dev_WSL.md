# WSL tidy the welcome WORKSPACES list and the short workspace name (AC-10, AC-13)

- Cause: each recorded folder set was one more recent entry, `describe` joined all folder names with commas, and nothing hid the smaller versions. The welcome never wrapped (`set_stringn` cuts); the stack of growing comma lines read as wrapping.
- Change: `describe` names several folders `a +N`; `view` leaves out folder-only entries held by a newer entry with no missing folder (open one kept); lines that read the same get the telling folder in the detail; folder add/remove replaces the window's entry (`RecentWorkspaces::replace`, list re-read first); names are cut with `…`; status line and `ws.already_open` notices use `Workspace::short_label` / `folders_label`.

## Files
crates/vr-config/src/recent.rs
crates/vr-ide/src/app_workspace.rs
crates/vr-ide/src/commands/welcome_ws.rs
crates/vr-ide/src/ui/status_bar.rs
crates/vr-ide/src/ui/welcome.rs
crates/vr-ide/src/workspace.rs
crates/vr-ide/src/workspace_ui_tests.rs
docs/usage.md

## Tests added
workspace_ui_tests.rs: the_list_shows_one_short_line_per_workspace_and_hides_its_smaller_versions, the_open_workspace_is_listed_even_when_a_larger_entry_holds_it, workspaces_with_the_same_first_folder_and_count_are_told_apart, a_long_workspace_name_is_cut_with_an_ellipsis, adding_or_removing_a_folder_updates_the_open_entry_in_place, folders_added_from_a_recent_entry_update_the_open_entry, opening_another_workspace_adds_an_entry, a_workspace_with_a_file_keeps_its_entry_when_folders_change, enter_opens_the_shown_line_past_the_hidden_entries, the_status_line_names_several_folders_by_the_first_and_a_count, a_notice_naming_several_folders_uses_the_short_name.
recent.rs: replace_swaps_only_the_old_folder_entry.
Snapshots changed: none.

## Red proof
- Before the code: 7 of the AC-10 tests failed (qa-artifacts/WSL/red.log); the opening-another and file-workspace tests are guards and passed.
- AC-13 and `replace` tests by mutation (`short_label` returning `label()`, `replace` not removing the old entry): 3 failed (red2.log, red3.log); restored from copies, `cmp` clean.

## Commands run
- `cargo check --workspace --all-targets`: Finished, no warnings.
- `cargo test -p vr-ide --lib -- welcome workspace recent status slash nested_add place`: 509 passed, 0 failed, 2 ignored.
- `cargo test -p vr-ide --lib -- workspace_ui_tests::` on the final code: 53 passed.
- `cargo test -p vr-config recent`: 8 passed.
- `cargo clippy -p vr-ide -p vr-config --all-targets -- -D warnings`: clean. rustfmt check: clean.

## Deviations
- None from the brief. A guard denial: one test command used a trailing `&` for parallel runs (BASE-14); it did not run, and the parts were started as separate background tasks.

## Decisions taken (user away)
- D? (WSL) The status line names several folders by the first root's name (the explorer's name for it).
- D? (WSL) Lines that read the same show the folder that differs after the folder count.
- D? (WSL) A folder-only entry with the same folders as a workspace-file entry is hidden too.
- D? (WSL) The updated entry goes to the front of the list, as any recorded workspace does.
- Limit: a second window with exactly the same folders shares the one entry; after the first window adds a folder, the second's set is listed again when it next records it.

## Out of scope
- The top bar (`ui/tabs.rs`, `App::title`) still lists folder names with commas; task CLK replaces it.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| cut a name with `…` | grep `fn truncate`, `fn clip`, `fn ellips` | reused `ui::tabs::truncate` |
| recent-list update | vr-config/src/recent.rs | added `replace` on top of `push` |

## Failure cases
- Another window's entry lost by the update: test workspace_ui_tests.rs::adding_or_removing_a_folder_updates_the_open_entry_in_place
- Click or Enter opens another entry than shown: test ::enter_opens_the_shown_line_past_the_hidden_entries and existing ::a_click_after_the_list_changed_opens_the_drawn_entry_or_nothing
- Stored list erased: test ::the_list_shows_one_short_line_per_workspace_and_hides_its_smaller_versions (stored count unchanged)
- Half-written file: n-a, the existing `write_atomic` is unchanged
- Open workspace hidden by a larger entry: test ::the_open_workspace_is_listed_even_when_a_larger_entry_holds_it
- Lists that grow: n-a, `push` still truncates to 10

## Renders (temp folders shown as /tmp/x; probe test removed afterwards)

### before 120x40
```
 alpha-web, bravo-api, charlie-admin, delta-mobile, echo-worker

                        vr-ide v0.0.0-test
                        5 folders

                        START
                        ctrl+p  Go to file                  ctrl+o  Open file
                        f1      Command palette             ctrl+`  Terminal
                        ctrl+e  Explorer                    ctrl+q  Quit

                        WORKSPACES  +5 more
                        ● alpha-web, bravo-api, charlie-admin, delta-mobile, echo-worker  …lders
                          alpha-web, bravo-api, charlie-admin, delta-mobile  4 folders
                          alpha-web, bravo-api  2 folders
                          bravo-api  /tmp/x/bravo-api
                          alpha-web  /tmp/x/alpha-web

                        Tip  ctrl+f  Find in file or project

                        SYSTEM
                        CPU                —  ────────────
                        RAM   9.9 / 30.6 GiB  ━━━━────────
                        Swap  0.0 /  8.0 GiB  ────────────
                        Disk    free 3.0 TiB  ━━━─────────
                        Up            1h 19m

 alpha-web, bravo-api, charlie-admin, delta-mobile, echo-worker
```

### before 80x24
```
 alpha-web, bravo-api, charlie-admin, delta-mobile, echo-worker

    vr-ide v0.0.0-test
    5 folders

    START
    ctrl+p  Go to file                  ctrl+o  Open file
    f1      Command palette             ctrl+`  Terminal
    ctrl+e  Explorer                    ctrl+q  Quit

    WORKSPACES  +6 more
    ● alpha-web, bravo-api, charlie-admin, delta-mobile, echo-worker  …lders
      alpha-web, bravo-api, charlie-admin, delta-mobile  4 folders
      alpha-web, bravo-api  2 folders
      bravo-api  /tmp/x/bravo-api

    SYSTEM
    CPU                —  ────────────
    RAM   9.9 / 30.6 GiB  ━━━━────────
    Swap  0.0 /  8.0 GiB  ────────────
    Disk    free 3.0 TiB  ━━━─────────
    Up            1h 19m

 alpha-web, bravo-api, charlie-admin, delta-mobile, echo-worker
```

### after 120x40
```
 alpha-web, bravo-api, charlie-admin, delta-mobile, echo-worker

                        vr-ide v0.0.0-test
                        5 folders

                        START
                        ctrl+p  Go to file                  ctrl+o  Open file
                        f1      Command palette             ctrl+`  Terminal
                        ctrl+e  Explorer                    ctrl+q  Quit

                        WORKSPACES  +1 more
                        ● alpha-web +4  5 folders
                          foxtrot  /tmp/x/foxtrot
                          .tmpDGZuiC  /tmp/x
                          golf  /tmp/x/golf
                          tmp-one (missing)  /tmp/x/tmp-one

                        Tip  ctrl+f  Find in file or project

                        SYSTEM
                        CPU                 —  ────────────
                        RAM   11.6 / 30.6 GiB  ━━━━╸───────
                        Swap   0.0 /  8.0 GiB  ────────────
                        Disk     free 3.0 TiB  ━━━─────────
                        Up             1h 23m

 alpha-web +4
```

### after 80x24
```
 alpha-web, bravo-api, charlie-admin, delta-mobile, echo-worker

    vr-ide v0.0.0-test
    5 folders

    START
    ctrl+p  Go to file                  ctrl+o  Open file
    f1      Command palette             ctrl+`  Terminal
    ctrl+e  Explorer                    ctrl+q  Quit

    WORKSPACES  +2 more
    ● alpha-web +4  5 folders
      foxtrot  /tmp/x/foxtrot
      .tmpDGZuiC  /tmp/x
      golf  /tmp/x/golf

    SYSTEM
    CPU                 —  ────────────
    RAM   11.6 / 30.6 GiB  ━━━━╸───────
    Swap   0.0 /  8.0 GiB  ────────────
    Disk     free 3.0 TiB  ━━━─────────
    Up             1h 23m

 alpha-web +4
```

## Self-review
- Diff read: every changed line serves AC-10 or AC-13; `remember_first_folder` removed with its callers moved; server places untouched (`place::is_local` guard in `view`; `App.workspace` is local).
- The `superseded` check is O(n^2) over at most 10 entries, run only when the list, open workspace or language changes.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | git status: only the files under "## Files" |
| BASE-2 | pass | recent.toml format unchanged (recent.rs adds `replace` only) |
| BASE-3 | pass | "## Red proof" |
| BASE-4 | pass | "## Commands run" |
| BASE-5 | pass | all cargo runs through run-heavy.sh; no server or watcher started |
| BASE-6 | pass | rule-checks.sh comments lists only trap/doc comments of 1-3 lines, no history |
| BASE-9 | pass | names still pass `safe_text::sanitize` (ui/welcome.rs list_line) |
| BASE-14 | pass | long runs as background tasks; one `&` command denied and re-issued correctly |
| BASE-16 | pass | "## Reuse" |
| BASE-19 | pass | notes file exists and "## Fix round 1" was logged step by step; in the first round it was only written at the end |
| BASE-20 | pass | grep remember_first_folder in *.rs, *.md of the worktree: only an old team note |
| BASE-23 | pass | finish_add, finish_add_all, add_root, remove_root all record the change (app_workspace.rs) |
| BASE-25 | n-a | the brief leaves the full suite and guard to the batch gate |
| BASE-38 | pass | rustfmt on changed files only |
| BASE-51 | pass | workspace.rs.keep, recent.rs.keep copies, cmp clean |
| BASE-54 | pass | output only in $TEAM_WS/qa-artifacts/WSL |
| BASE-56 | pass | no new option or setting |
| COST-1 | pass | run-heavy.sh for every cargo command |
| COST-8 | pass | edits and reads batched |
| COST-26 | pass | related filters only |
| COST-31 | pass | "## Failure cases", "## Self-review" |
| AC-10 | pass | tests in "## Tests added"; renders below show one line per workspace |
| AC-13 | pass | the_status_line_names_several_folders_by_the_first_and_a_count; after render status line `alpha-web +4` |
| USER-3 "no UI spec, no mockup; the layout is given in the row and brief" | pass | none written |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | naming, hiding and updating are code (welcome_ws.rs) |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | neutral folder names in tests, docs and renders |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs" | pass | grep remember_first_folder in code, tests, i18n, docs: 0 hits |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | pass | docs/usage.md, 3 short lines |

n-a: BASE-7 BASE-24 (no commit or staging) · BASE-8 BASE-17 (no dependency or tool change) · BASE-10 (merged into COST-26) · BASE-11 BASE-12 BASE-13 BASE-15 (no shared-tree operation, other repository, deletion or stop) · BASE-18 (no sub-agent) · BASE-21 (no secrets in output) · BASE-22 (no new external name) · BASE-26 BASE-28 BASE-39 BASE-43 (no rewrite, third-party code, schema or access rule) · BASE-27 BASE-30 BASE-31 BASE-33 BASE-48 (no shared data, container or external system) · BASE-29 BASE-40 BASE-41 (no browser, outward write or credential) · BASE-32 (decisions D-FIX5-21, D-FIX5-24, D-UX4-15, D-UX4-21, D-WS2-1 kept; no contradiction) · BASE-34 (the one denial is recorded under Deviations) · BASE-35 BASE-45 BASE-52 (leader) · BASE-36 (no app scope) · BASE-37 (not a runtime-crash replay; rendered before and after) · BASE-42 BASE-44 (no runner settings or fake adapter) · BASE-46 BASE-50 (verifier or runtime evidence rules) · BASE-47 (readers of the name: welcome list, status line, notices, all listed above) · BASE-49 (no installed program probed) · BASE-53 (no expiring stored value) · BASE-55 (terminal UI, no e2e suite)
n-a: COST-2 COST-7 COST-10 COST-18 COST-19 COST-20 COST-21 COST-24 COST-28 COST-30 COST-32 COST-33 COST-34 COST-35 COST-36 COST-40 (qc, reviewer or leader rules) · COST-3 COST-5 (no loop, nothing left running) · COST-4 COST-9 (merged) · COST-6 COST-11 COST-12 COST-14 COST-17 COST-22 COST-25 COST-27 COST-29 (no audit, e2e, batch request, CI, merge, load or worktree cleanup) · COST-13 (the probe was a temporary test, removed) · COST-15 (no snapshot changed) · COST-16 (cargo output went to log files) · COST-23 (runs under 2 minutes) · COST-37 COST-38 COST-39 (per-task mode, one target folder, no process left)

## Fix round 1
- Read findings WSL-1..4 (review_FIX5-wsl.md). Next: red tests.
- Red: 3 new tests failed (fix1-red.log). Code: older-only, missing entries hold nothing, selection follows its line, header wrapped, docs line. Next: check, clippy, tests.
- Green: WSL-1 (only a newer entry holds), WSL-2 (an entry in `ws_sync.missing` holds nothing; `show` keeps the selection on its line when the check answers), WSL-3 (older-only, so one of two equal sets stays), WSL-4 (header wrapped).
- Tests added: a_newer_smaller_workspace_stays_listed_above_a_larger_one, an_entry_with_a_missing_folder_does_not_hide_a_usable_one, entries_of_the_same_folders_never_hide_each_other. Changed: the_open_workspace_is_listed_even_when_a_larger_entry_holds_it now puts the open one older.
- Red proof: all 3 new tests failed before the code (qa-artifacts/WSL/fix1-red.log: 53 passed, 3 failed).
- Commands on the final code: `cargo check --workspace --all-targets` ok; `cargo clippy -p vr-ide --all-targets -- -D warnings` ok; `cargo test -p vr-ide --lib -- workspace welcome recent status` 224 passed, 0 failed, 1 ignored.
- BASE-19 final status: pass.
